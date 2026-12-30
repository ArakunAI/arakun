//! Turning off what Claude Code loads with every message but a person never
//! uses, and turning it back on: a plugin, an MCP server (in one folder or
//! everywhere) or personal and project skills.
//!
//! Every fix is kept in `context-fixes.json` (see [`crate::paths`]) with what
//! it takes to undo it, so Undo still works after a restart. Nothing is
//! deleted: a removed server's config waits in that record, and a skill's
//! folder moves to a `skills-off` folder next to `skills`.
//!
//! Every call is blocking (files, and `claude plugin` for plugins): run them
//! off the main thread.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{Context as _, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::claude_ext;
use crate::t;

/// What a finding or an item suggests doing about it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "action")]
pub enum Fix {
    /// Turn a plugin off for the user, as `claude plugin disable` does. `id`
    /// is the plugin's id as the Marketplace has it
    /// (`posthog@claude-plugins-official`), or its short name (`posthog`) when
    /// the install could not be found.
    PluginOff { id: String },
    /// Turn an MCP server off. `name` is Claude's name for it (`doop`,
    /// `plugin:linear:linear`, `claude.ai Gmail`). `plugin` is the id of the
    /// plugin it comes with: Claude Code can't drop one server of a plugin
    /// everywhere, so [`Reach::Everywhere`] turns that plugin off.
    ServerOff {
        name: String,
        plugin: Option<String>,
    },
    /// Turn personal or project skills off (`ship-pr`). A plugin's skills
    /// can't be turned off one by one; they are never listed here.
    SkillsOff { names: Vec<String> },
    /// Set `CLAUDE_CODE_SUBAGENT_MODEL` in `~/.claude/settings.json` so
    /// subagents run on a lighter model instead of inheriting Opus.
    SubagentModel { model: String },
    /// Nothing Arakun can change; the finding's place says where to look.
    None,
}

/// Where a [`Fix::ServerOff`] applies. Plugins and skills ignore it: a
/// plugin is turned off for the user, and a skill where its folder is: one
/// in `~/.claude/skills` in every project (see [`skill_scopes`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reach {
    /// In this project, as `/mcp` → disable does it: the server's name goes
    /// in `disabledMcpServers` of the project's entry in `~/.claude.json`,
    /// which Claude Code honors for every kind of server (user, local, any
    /// `.mcp.json` from the folder up, plugin, claude.ai). Claude Code keys
    /// that entry by the repository's main checkout, so every worktree
    /// (Arakun's environments, including ones made later) shares it; outside
    /// a repository it keys the folder itself. See [`project_folders`].
    #[default]
    Folder,
    /// In every folder: the server leaves `~/.claude.json`.
    Everywhere,
}

/// A fix that was applied, with what undoes it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FixRecord {
    /// Pass it to [`undo`].
    pub id: String,
    pub fix: Fix,
    pub reach: Reach,
    /// The folder it was applied in.
    pub cwd: PathBuf,
    /// Unix seconds.
    pub at: u64,
    /// Skills of a [`Fix::SkillsOff`] left as they were, each with why: a
    /// plugin's, built into Claude Code, or not found.
    #[serde(default)]
    pub skipped: Vec<(String, String)>,
    /// The folders a [`Reach::Folder`] server fix turned the server off in.
    #[serde(default)]
    pub folders: Vec<PathBuf>,
    /// The skills a [`Fix::SkillsOff`] turned off, each with where it was.
    #[serde(default)]
    pub skills: Vec<(String, SkillScope)>,
    /// Private: it can hold a removed server's config, keys and all.
    undo: Undo,
}

/// How to undo a fix. It can hold a server's config, secrets and all: it is
/// only kept in a private file, never shown: its `Debug` leaves the config out.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
enum Undo {
    /// Turn the plugin back on.
    PluginOn { id: String },
    /// Take `name` out of the list each entry names in `file`
    /// (`~/.claude.json`).
    Unlist {
        file: PathBuf,
        name: String,
        entries: Vec<Listed>,
    },
    /// Put the server's config back in `file`, at `index` among the
    /// servers: under the project `project` for a local server, at the top
    /// for a user one.
    Restore {
        file: PathBuf,
        project: Option<String>,
        name: String,
        index: usize,
        config: Value,
    },
    /// Move each folder back: `(where it is now, where it was)`.
    MoveBack { moves: Vec<(PathBuf, PathBuf)> },
    /// Restore an `env` entry in `~/.claude/settings.json`.
    SettingsEnv {
        file: PathBuf,
        key: String,
        /// What the fix wrote: undo leaves the entry alone when it has changed since.
        written: String,
        previous: Option<String>,
        created_env: bool,
        created_file: bool,
    },
}

/// One folder's list a fix added a server's name to: the list `key`
/// (`disabledMcpServers`) of the project `project`. `new_key` and
/// `new_project`: the fix made the list or the project's entry, so undo takes
/// them away again when nothing else is in them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Listed {
    project: String,
    // Not a secret: the name of a list in `~/.claude.json`.
    key: String,
    new_key: bool,
    new_project: bool,
}

impl std::fmt::Debug for Undo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Undo::PluginOn { id } => f.debug_struct("PluginOn").field("id", id).finish(),
            Undo::Unlist { name, entries, .. } => f
                .debug_struct("Unlist")
                .field("name", name)
                .field("entries", entries)
                .finish_non_exhaustive(),
            Undo::Restore { project, name, .. } => f
                .debug_struct("Restore")
                .field("project", project)
                .field("name", name)
                .field("config", &"[redacted]")
                .finish_non_exhaustive(),
            Undo::MoveBack { moves } => f.debug_struct("MoveBack").field("moves", moves).finish(),
            Undo::SettingsEnv {
                key,
                previous,
                created_env,
                created_file,
                ..
            } => f
                .debug_struct("SettingsEnv")
                .field("key", key)
                .field("previous", previous)
                .field("created_env", created_env)
                .field("created_file", created_file)
                .finish_non_exhaustive(),
        }
    }
}

/// What is installed, so a report suggests only fixes that can work.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Installed {
    /// A plugin's short name (`posthog`) → its id
    /// (`posthog@claude-plugins-official`). A short name two marketplaces
    /// share is left out.
    pub plugins: BTreeMap<String, String>,
    /// Personal skills, and the project skills of the folders asked about.
    pub skills: BTreeSet<String>,
    /// `env.CLAUDE_CODE_SUBAGENT_MODEL` in `~/.claude/settings.json`, if set.
    pub subagent_model: Option<String>,
}

impl Installed {
    /// The id of the plugin `short`, or `short` when it is not known.
    pub fn plugin_id(&self, short: &str) -> String {
        self.plugins
            .get(short)
            .cloned()
            .unwrap_or_else(|| short.to_string())
    }
}

/// The installed plugins, and the skills in `~/.claude/skills` and in each
/// of `cwds`' `.claude/skills`. Blocking, but only lists folders.
pub fn installed(cwds: &[PathBuf]) -> Installed {
    installed_in(&crate::platform::home(), cwds)
}

/// Applies `fix` in `cwd` and keeps how to undo it.
pub fn apply(fix: &Fix, cwd: &Path, reach: Reach) -> Result<FixRecord> {
    apply_with(fix, cwd, reach, &[])
}

/// [`apply`], where a [`Reach::Folder`] server fix also covers `also`: the
/// folders the project's sessions ran in (the `folders` of a `Project` in the
/// Usage report), such as a subfolder Claude Code was started in.
pub fn apply_with(fix: &Fix, cwd: &Path, reach: Reach, also: &[PathBuf]) -> Result<FixRecord> {
    Env::real().apply(fix, cwd, reach, also)
}

/// The folders whose entries in `~/.claude.json` a [`Reach::Folder`] fix
/// in `cwd` writes: Claude Code's project of `cwd` and of each of `also`,
/// each once. Only reads files.
pub fn project_folders(cwd: &Path, also: &[PathBuf]) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for dir in std::iter::once(cwd).chain(also.iter().map(PathBuf::as_path)) {
        if !dir.is_dir() {
            continue;
        }
        let key = claude_project(dir);
        if !out.contains(&key) {
            out.push(key);
        }
    }
    out
}

/// The folder Claude Code keeps `dir`'s project settings under: the main
/// checkout of the repository `dir` is in (a worktree's `.git` file names
/// its git folder, whose `commondir` leads to the main one), or `dir` itself
/// outside a repository. As a real path, as Claude Code writes it.
fn claude_project(dir: &Path) -> PathBuf {
    let real = crate::platform::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    let Some(top) = real.ancestors().find(|a| a.join(".git").exists()) else {
        return real;
    };
    let main = (|| {
        let text = std::fs::read_to_string(top.join(".git")).ok()?;
        let gitdir = top.join(text.trim().strip_prefix("gitdir:")?.trim());
        let common = std::fs::read_to_string(gitdir.join("commondir")).ok()?;
        let common = crate::platform::canonicalize(gitdir.join(common.trim())).ok()?;
        common.parent().map(Path::to_path_buf)
    })();
    main.unwrap_or_else(|| top.to_path_buf())
}

/// Undoes the fix [`apply`] returned as `record_id`, and forgets it.
pub fn undo(record_id: &str) -> Result<()> {
    Env::real().undo(record_id)
}

/// The fixes applied and not undone, newest first.
pub fn applied() -> Vec<FixRecord> {
    Env::real().applied()
}

/// Where the fixes act and are kept. Tests use a home and a record of their
/// own, and a stand-in for `claude plugin`.
struct Env {
    home: PathBuf,
    file: PathBuf,
    plugin: fn(&Path, &str, bool) -> Result<()>,
}

/// One apply or undo at a time, so two never save the record over each other.
static LOCK: Mutex<()> = Mutex::new(());

const CONFIG: &str = ".claude.json";
const SETTINGS: &str = ".claude/settings.json";
const SUBAGENT_MODEL_VAR: &str = "CLAUDE_CODE_SUBAGENT_MODEL";
const OFF: &str = "disabledMcpServers";

impl Env {
    fn real() -> Env {
        Env {
            home: crate::platform::home(),
            file: crate::paths::shared(crate::paths::CONTEXT_FIXES),
            plugin: claude_ext::set_plugin,
        }
    }

    fn records(&self) -> Vec<FixRecord> {
        crate::stored::load(&self.file).unwrap_or_default()
    }

    fn save(&self, records: &[FixRecord]) -> Result<()> {
        let bytes = serde_json::to_vec_pretty(records)?;
        crate::stored::write(&self.file, &bytes)
            .with_context(|| format!("could not save {}", self.file.display()))
    }

    fn applied(&self) -> Vec<FixRecord> {
        let mut v = self.records();
        v.sort_by_key(|r| std::cmp::Reverse(r.at));
        v
    }

    fn apply(&self, fix: &Fix, cwd: &Path, reach: Reach, also: &[PathBuf]) -> Result<FixRecord> {
        let _held = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut records = self.records();
        let (undo, skipped) = self.change(fix, cwd, reach, also)?;
        let skills = match &undo {
            Undo::MoveBack { moves } => moves
                .iter()
                .map(|(_, was)| {
                    let name = was.file_name().unwrap_or_default().to_string_lossy();
                    (name.into_owned(), scope_of_skill(&self.home, was))
                })
                .collect(),
            _ => Vec::new(),
        };
        let folders = match &undo {
            Undo::Unlist { entries, .. } => {
                entries.iter().map(|e| PathBuf::from(&e.project)).collect()
            }
            _ => Vec::new(),
        };
        let at = crate::model::unix_now();
        let mut n = 0;
        let id = loop {
            let id = format!("{at:x}-{n}");
            if !records.iter().any(|r| r.id == id) {
                break id;
            }
            n += 1;
        };
        let record = FixRecord {
            id,
            fix: fix.clone(),
            reach,
            cwd: cwd.to_path_buf(),
            at,
            skipped,
            folders,
            skills,
            undo,
        };
        records.push(record.clone());
        if let Err(e) = self.save(&records) {
            // A change nobody could undo is worse than none.
            return Err(match self.revert(&record) {
                Ok(()) => e.context("so the change was undone"),
                Err(back) => e.context(format!("and undoing the change failed too: {back}")),
            });
        }
        Ok(record)
    }

    fn undo(&self, record_id: &str) -> Result<()> {
        let _held = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut records = self.records();
        let i = records
            .iter()
            .position(|r| r.id == record_id)
            .ok_or_else(|| anyhow!("there is no fix {record_id} to undo"))?;
        self.revert(&records[i])?;
        records.remove(i);
        self.save(&records)
    }

    /// Makes the change, and says how to undo it.
    fn change(
        &self,
        fix: &Fix,
        cwd: &Path,
        reach: Reach,
        also: &[PathBuf],
    ) -> Result<(Undo, Vec<(String, String)>)> {
        match fix {
            Fix::PluginOff { id } => Ok((self.plugin_off(cwd, id)?, Vec::new())),
            Fix::ServerOff { name, plugin } => Ok((
                self.server_off(cwd, name, plugin.as_deref(), reach, also)?,
                Vec::new(),
            )),
            Fix::SkillsOff { names } => self.skills_off(cwd, names),
            Fix::SubagentModel { model } => Ok((self.subagent_model_set(model)?, Vec::new())),
            Fix::None => bail!("there is nothing to change for this one"),
        }
    }

    fn subagent_model_set(&self, model: &str) -> Result<Undo> {
        let model = model.trim();
        if model.is_empty() || model.chars().any(|c| c.is_whitespace() || c.is_control()) {
            bail!("model name must be non-empty with no spaces");
        }
        let file = self.home.join(SETTINGS);
        let created_file = !file.exists();
        if created_file {
            if let Some(parent) = file.parent() {
                std::fs::create_dir_all(parent)
                    .with_context(|| format!("could not create {}", parent.display()))?;
            }
            crate::durable::replace_private(&file, b"{}\n")
                .with_context(|| format!("could not create {}", file.display()))?;
        }
        let (previous, created_env) = edit_json(&file, |doc| {
            let root = doc
                .as_object_mut()
                .ok_or_else(|| anyhow!("{} must contain a JSON object", file.display()))?;
            let created_env = !root.contains_key("env") || root["env"].is_null();
            let env = root
                .entry("env".to_string())
                .or_insert_with(|| Value::Object(Map::new()));
            if env.is_null() {
                *env = Value::Object(Map::new());
            }
            let env_map = env
                .as_object_mut()
                .ok_or_else(|| anyhow!("env in {} is not a JSON object", file.display()))?;
            let previous = env_map
                .get(SUBAGENT_MODEL_VAR)
                .and_then(Value::as_str)
                .map(str::to_string);
            env_map.insert(
                SUBAGENT_MODEL_VAR.to_string(),
                Value::String(model.to_string()),
            );
            Ok((previous, created_env))
        })?;
        Ok(Undo::SettingsEnv {
            file,
            key: SUBAGENT_MODEL_VAR.to_string(),
            written: model.to_string(),
            previous,
            created_env,
            created_file,
        })
    }

    fn plugin_off(&self, cwd: &Path, id: &str) -> Result<Undo> {
        let id = if id.contains('@') {
            id.to_string()
        } else {
            installed_in(&self.home, &[]).plugin_id(id)
        };
        (self.plugin)(self.dir(cwd), &id, false)?;
        Ok(Undo::PluginOn { id })
    }

    /// `cwd`, or the home folder when `cwd` is gone: `claude` won't start
    /// in a folder that does not exist.
    fn dir<'a>(&'a self, cwd: &'a Path) -> &'a Path {
        if cwd.is_dir() { cwd } else { &self.home }
    }

    fn server_off(
        &self,
        cwd: &Path,
        name: &str,
        plugin: Option<&str>,
        reach: Reach,
        also: &[PathBuf],
    ) -> Result<Undo> {
        let file = self.home.join(CONFIG);
        match reach {
            Reach::Folder => {
                let folders: Vec<(PathBuf, &str)> = project_folders(cwd, also)
                    .into_iter()
                    .map(|f| (f, OFF))
                    .collect();
                unlist_add(&file, &folders, name)
            }
            Reach::Everywhere => match (scope_of(&file, &self.home, cwd, name), plugin) {
                (_, Some(p)) => self.plugin_off(cwd, p),
                (Some(Where::Plugin(p)), None) => self.plugin_off(cwd, &p),
                (Some(Where::User), None) => take_server(&file, None, name),
                (Some(Where::Local(key)), None) => take_server(&file, Some(key), name),
                (Some(Where::Project(mcp_json)), None) => bail!(
                    "{name} is defined in {}, which Claude Code loads for every folder under \
                     it and Arakun doesn't edit. Turn it off in this project instead, or take it \
                     out of that file.",
                    mcp_json.display()
                ),
                (Some(Where::ClaudeAi), None) => bail!(
                    "{name} is a connector of your claude.ai account. Turn it off in claude.ai, \
                     under Settings › Connectors."
                ),
                (None, None) => bail!(
                    "{name} is not in ~/.claude.json, in a .mcp.json of {} or a folder above it, \
                     or in a plugin. Your organization may manage it (managed-mcp.json); turn it \
                     off in this project instead.",
                    cwd.display()
                ),
            },
        }
    }

    fn skills_off(&self, cwd: &Path, names: &[String]) -> Result<(Undo, Vec<(String, String)>)> {
        let mut moves: Vec<(PathBuf, PathBuf)> = Vec::new();
        let mut skipped = Vec::new();
        for name in names {
            if let Some((plugin, _)) = name.split_once(':') {
                skipped.push((
                    name.clone(),
                    t!("agent-context-fix-skip-plugin", plugin = plugin).to_string(),
                ));
                continue;
            }
            if !skill_name(name) {
                skipped.push((
                    name.clone(),
                    t!("agent-context-fix-skip-not-skill").to_string(),
                ));
                continue;
            }
            match skill_folder(&self.home, cwd, name) {
                Some((_, to)) if to.symlink_metadata().is_ok() => skipped.push((
                    name.clone(),
                    t!(
                        "agent-context-fix-skip-in-the-way",
                        path = to.display().to_string()
                    )
                    .to_string(),
                )),
                Some(found) => moves.push(found),
                None => skipped.push((
                    name.clone(),
                    t!("agent-context-fix-skip-not-found").to_string(),
                )),
            }
        }
        if moves.is_empty() {
            let why: Vec<String> = skipped.iter().map(|(n, w)| format!("{n}: {w}")).collect();
            bail!("no skill could be turned off ({})", why.join("; "));
        }
        let mut done: Vec<(PathBuf, PathBuf)> = Vec::new();
        for (from, to) in &moves {
            let moved = to
                .parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| std::fs::rename(from, to));
            if let Err(e) = moved {
                // All or none: put back what moved already.
                for (now, was) in done.iter().rev() {
                    let _ = std::fs::rename(now, was);
                }
                bail!("could not move {} to {}: {e}", from.display(), to.display());
            }
            done.push((to.clone(), from.clone()));
        }
        Ok((Undo::MoveBack { moves: done }, skipped))
    }

    fn revert(&self, record: &FixRecord) -> Result<()> {
        match &record.undo {
            Undo::PluginOn { id } => (self.plugin)(self.dir(&record.cwd), id, true),
            Undo::Unlist {
                file,
                name,
                entries,
            } => unlist_remove(file, name, entries),
            Undo::Restore {
                file,
                project,
                name,
                index,
                config,
            } => put_server(file, project.as_deref(), name, *index, config),
            Undo::MoveBack { moves } => {
                if let Some((_, was)) = moves.iter().find(|(_, was)| was.symlink_metadata().is_ok())
                {
                    bail!("{} is there again: move it away first", was.display());
                }
                if let Some((now, _)) = moves
                    .iter()
                    .find(|(now, _)| now.symlink_metadata().is_err())
                {
                    bail!("{} is gone, so it can't be moved back", now.display());
                }
                for (now, was) in moves {
                    std::fs::rename(now, was).with_context(|| {
                        // l10n: an error, like the bail! ones around it.
                        format!("could not move {} back to {}", now.display(), was.display())
                    })?;
                }
                Ok(())
            }
            Undo::SettingsEnv {
                file,
                key,
                written,
                previous,
                created_env,
                created_file,
            } => {
                if !file.exists() {
                    return Ok(());
                }
                let remove_file = edit_json(file, |doc| {
                    let Some(root) = doc.as_object_mut() else {
                        return Ok(false);
                    };
                    if let Some(env) = root.get_mut("env").and_then(Value::as_object_mut) {
                        if env.get(key).and_then(Value::as_str) != Some(written.as_str()) {
                            bail!("{key} has changed since: edit {} by hand", file.display());
                        }
                        match previous {
                            Some(val) => {
                                env.insert(key.clone(), Value::String(val.clone()));
                            }
                            None => {
                                env.remove(key);
                            }
                        }
                        if *created_env && env.is_empty() {
                            root.remove("env");
                        }
                    }
                    Ok(*created_file && root.is_empty())
                })?;
                if remove_file {
                    let _ = std::fs::remove_file(file);
                }
                Ok(())
            }
        }
    }
}

fn installed_in(home: &Path, cwds: &[PathBuf]) -> Installed {
    let mut out = Installed::default();
    let settings: Value = crate::durable::load_json(home.join(SETTINGS)).unwrap_or(Value::Null);
    out.subagent_model = settings["env"][SUBAGENT_MODEL_VAR]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let list: Value =
        crate::durable::load_json(home.join(".claude/plugins/installed_plugins.json"))
            .unwrap_or(Value::Null);
    let mut shared: BTreeSet<String> = BTreeSet::new();
    for id in list["plugins"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(k, _)| k)
    {
        let short = id.split('@').next().unwrap_or(id).to_string();
        if out.plugins.insert(short.clone(), id.clone()).is_some() {
            shared.insert(short);
        }
    }
    out.plugins.retain(|short, _| !shared.contains(short));
    let mut roots = vec![home.join(".claude/skills")];
    roots.extend(cwds.iter().map(|c| c.join(".claude/skills")));
    for root in roots {
        for e in std::fs::read_dir(&root).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if !name.starts_with('.') && e.path().join("SKILL.md").is_file() {
                out.skills.insert(name);
            }
        }
    }
    out
}

/// A skill's folder, and where it goes while it is off: the personal one
/// first, as Claude Code picks it over a project one of the same name.
fn skill_folder(home: &Path, cwd: &Path, name: &str) -> Option<(PathBuf, PathBuf)> {
    let mut claude_dirs = vec![home.join(".claude")];
    if cwd != home {
        claude_dirs.push(cwd.join(".claude"));
    }
    claude_dirs.into_iter().find_map(|dir| {
        let from = dir.join("skills").join(name);
        from.symlink_metadata()
            .is_ok()
            .then(|| (from, dir.join("skills-off").join(name)))
    })
}

/// Where a skill lives, which says what turning it off reaches.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkillScope {
    /// `~/.claude/skills`: yours, so it goes off in every project.
    User,
    /// The project's `.claude/skills`: off in this project only.
    Project,
    /// A plugin's: only turning the plugin off removes it.
    Plugin,
    /// Built into Claude Code, or not found: it can't be turned off here.
    Unknown,
}

/// Where each of `names` lives as seen from `cwd`, so a confirmation can say
/// how many turn off everywhere. Only reads folders.
pub fn skill_scopes(names: &[String], cwd: &Path) -> Vec<(String, SkillScope)> {
    scopes_in(&crate::platform::home(), names, cwd)
}

fn scopes_in(home: &Path, names: &[String], cwd: &Path) -> Vec<(String, SkillScope)> {
    names
        .iter()
        .map(|n| {
            let scope = if n.contains(':') {
                SkillScope::Plugin
            } else if !skill_name(n) {
                SkillScope::Unknown
            } else {
                match skill_folder(home, cwd, n) {
                    Some((from, _)) => scope_of_skill(home, &from),
                    None => SkillScope::Unknown,
                }
            };
            (n.clone(), scope)
        })
        .collect()
}

/// A name that can only be a skill folder's, never a path out of it.
fn skill_name(name: &str) -> bool {
    !name.is_empty() && !name.contains(['/', '\\']) && !name.starts_with('.')
}

fn scope_of_skill(home: &Path, folder: &Path) -> SkillScope {
    if folder.starts_with(home.join(".claude/skills")) {
        SkillScope::User
    } else {
        SkillScope::Project
    }
}

/// Where a server is configured, as far as the files say.
#[derive(Clone, Debug, PartialEq)]
enum Where {
    User,
    /// Under this project key of `~/.claude.json`.
    Local(String),
    /// In this `.mcp.json`: the folder's or one above it.
    Project(PathBuf),
    /// The plugin's short name.
    Plugin(String),
    ClaudeAi,
}

/// The scope Claude Code takes `name` from in `cwd`: local, then the nearest
/// `.mcp.json` from `cwd` up (Claude Code reads every one up to the root;
/// `~/.mcp.json` is one of them), then user.
fn scope_of(file: &Path, home: &Path, cwd: &Path, name: &str) -> Option<Where> {
    let state: Value = crate::durable::load_json(file).unwrap_or(Value::Null);
    if let Some(projects) = state["projects"].as_object() {
        // The key Claude Code reads now (the main checkout), then the folder's own,
        // which older versions wrote.
        for dir in [claude_project(cwd), cwd.to_path_buf()] {
            let key = project_key(projects, &dir);
            if projects
                .get(&key)
                .is_some_and(|p| !p["mcpServers"][name].is_null())
            {
                return Some(Where::Local(key));
            }
        }
    }
    let real = crate::platform::canonicalize(cwd).unwrap_or_else(|_| cwd.to_path_buf());
    for dir in real.ancestors().chain([home]) {
        let path = dir.join(".mcp.json");
        let mcp_json: Value = crate::durable::load_json(&path).unwrap_or(Value::Null);
        if !mcp_json["mcpServers"][name].is_null() {
            return Some(Where::Project(path));
        }
    }
    if !state["mcpServers"][name].is_null() {
        return Some(Where::User);
    }
    if let Some(rest) = name.strip_prefix("plugin:") {
        return rest
            .split_once(':')
            .map(|(p, _)| Where::Plugin(p.to_string()));
    }
    name.starts_with("claude.ai ").then_some(Where::ClaudeAi)
}

/// The key of `cwd` among `~/.claude.json`'s projects: the one there, as
/// [`claude_ext`] reads it, or the real path as Claude Code writes it for a new one.
fn project_key(projects: &Map<String, Value>, cwd: &Path) -> String {
    let keys = super::claude_ext::project_keys(cwd);
    keys.iter()
        .find(|k| projects.contains_key(k.as_str()))
        .cloned()
        .unwrap_or_else(|| super::claude_ext::claude_key(cwd))
}

/// Edits a JSON file in place. One that doesn't parse is never written over,
/// a symlink stays a link, and the last newline stays as it was. The file
/// stays private: `~/.claude.json` holds keys.
fn edit_json<T>(file: &Path, edit: impl FnOnce(&mut Value) -> Result<T>) -> Result<T> {
    let file = crate::platform::canonicalize(file).unwrap_or_else(|_| file.to_path_buf());
    let bytes =
        std::fs::read(&file).with_context(|| format!("could not read {}", file.display()))?;
    let mut doc: Value = serde_json::from_slice(&bytes)
        .map_err(|e| anyhow!("{} is not valid JSON ({e}); fix it first", file.display()))?;
    let out = edit(&mut doc)?;
    let mut text = serde_json::to_vec_pretty(&doc)?;
    if bytes.ends_with(b"\n") {
        text.push(b'\n');
    }
    crate::durable::replace_private(&file, &text)
        .with_context(|| format!("could not save {}", file.display()))?;
    Ok(out)
}

/// `map` without `key`, the others kept in order; where it was, and its value.
fn take(map: &mut Map<String, Value>, key: &str) -> Option<(usize, Value)> {
    let index = map.keys().position(|k| k == key)?;
    let mut found = None;
    *map = std::mem::take(map)
        .into_iter()
        .filter_map(|(k, v)| {
            if k == key {
                found = Some(v);
                None
            } else {
                Some((k, v))
            }
        })
        .collect();
    found.map(|v| (index, v))
}

fn object<'a>(v: &'a mut Value, what: &str) -> Result<&'a mut Map<String, Value>> {
    if v.is_null() {
        *v = Value::Object(Map::new());
    }
    v.as_object_mut()
        .ok_or_else(|| anyhow!("{what} in ~/.claude.json is not what Claude Code writes"))
}

/// Adds `name` to each folder's list (the key beside it), making what is
/// missing. A folder where it is off already is left as it is.
fn unlist_add(file: &Path, folders: &[(PathBuf, &str)], name: &str) -> Result<Undo> {
    if !file.exists() {
        bail!("there is no ~/.claude.json: start Claude Code once first");
    }
    let entries = edit_json(file, |doc| {
        let projects = object(&mut doc["projects"], "projects")?;
        let mut entries: Vec<Listed> = Vec::new();
        for (folder, key) in folders {
            let project = project_key(projects, folder);
            if entries.iter().any(|e| e.project == project) {
                continue;
            }
            let new_project = !projects.contains_key(&project);
            let entry = object(
                projects.entry(project.clone()).or_insert(Value::Null),
                // l10n: goes into an error.
                "a folder's entry",
            )?;
            let new_key = !entry.contains_key(*key);
            let list = entry
                .entry(key.to_string())
                .or_insert_with(|| Value::Array(Vec::new()))
                .as_array_mut()
                .ok_or_else(|| anyhow!("{key} in ~/.claude.json is not a list"))?;
            if list.iter().any(|n| n.as_str() == Some(name)) {
                continue;
            }
            list.push(Value::String(name.to_string()));
            entries.push(Listed {
                project,
                key: key.to_string(),
                new_key,
                new_project,
            });
        }
        if entries.is_empty() {
            bail!("{name} is off in this project already");
        }
        Ok(entries)
    })?;
    Ok(Undo::Unlist {
        file: file.to_path_buf(),
        name: name.to_string(),
        entries,
    })
}

fn unlist_remove(file: &Path, name: &str, entries: &[Listed]) -> Result<()> {
    edit_json(file, |doc| {
        let Some(projects) = doc["projects"].as_object_mut() else {
            return Ok(());
        };
        for e in entries {
            let Some(entry) = projects.get_mut(&e.project).and_then(Value::as_object_mut) else {
                continue;
            };
            if let Some(list) = entry.get_mut(&e.key).and_then(Value::as_array_mut) {
                // Only the one entry the fix added.
                if let Some(i) = list.iter().rposition(|n| n.as_str() == Some(name)) {
                    list.remove(i);
                }
                if e.new_key && list.is_empty() {
                    take(entry, &e.key);
                }
            }
            if e.new_project && entry.is_empty() {
                take(projects, &e.project);
            }
        }
        Ok(())
    })
}

/// Takes a user server (`project` None) or a local one out of the file,
/// keeping its config to put back.
fn take_server(file: &Path, project: Option<String>, name: &str) -> Result<Undo> {
    let (index, config) = edit_json(file, |doc| {
        let servers = match &project {
            Some(p) => &mut doc["projects"][p.as_str()]["mcpServers"],
            None => &mut doc["mcpServers"],
        };
        servers
            .as_object_mut()
            .and_then(|s| take(s, name))
            .ok_or_else(|| anyhow!("{name} is not in ~/.claude.json anymore"))
    })?;
    Ok(Undo::Restore {
        file: file.to_path_buf(),
        project,
        name: name.to_string(),
        index,
        config,
    })
}

fn put_server(
    file: &Path,
    project: Option<&str>,
    name: &str,
    index: usize,
    config: &Value,
) -> Result<()> {
    edit_json(file, |doc| {
        let slot = match project {
            Some(p) => &mut object(&mut doc["projects"], "projects")?
                .entry(p.to_string())
                .or_insert(Value::Null)["mcpServers"],
            None => &mut doc["mcpServers"],
        };
        let servers = object(slot, "mcpServers")?;
        match servers.get(name) {
            Some(now) if now == config => return Ok(()),
            Some(_) => bail!("a server named {name} is there again: remove it first"),
            None => {}
        }
        let mut entries: Vec<(String, Value)> = std::mem::take(servers).into_iter().collect();
        entries.insert(index.min(entries.len()), (name.to_string(), config.clone()));
        *servers = entries.into_iter().collect();
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::cell::RefCell;

    thread_local! {
        /// Every `(id, enabled)` the stand-in for `claude plugin` was asked.
        static PLUGINS: RefCell<Vec<(String, bool)>> = const { RefCell::new(Vec::new()) };
    }

    fn fake_plugin(_cwd: &Path, id: &str, enabled: bool) -> Result<()> {
        PLUGINS.with_borrow_mut(|p| p.push((id.to_string(), enabled)));
        Ok(())
    }

    /// A home and a repository of their own, never the real `~/.claude`.
    struct Fixture {
        root: PathBuf,
        home: PathBuf,
        repo: PathBuf,
    }

    impl Fixture {
        fn new(tag: &str) -> Fixture {
            let root =
                std::env::temp_dir().join(format!("arakun-fix-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(&root).unwrap();
            // As Claude Code writes paths: real ones (`/private/var` on macOS).
            let root = crate::platform::canonicalize(&root).unwrap();
            let home = root.join("home");
            let repo = root.join("repo");
            std::fs::create_dir_all(home.join(".claude/plugins")).unwrap();
            std::fs::create_dir_all(&repo).unwrap();
            let state = json!({
                "numStartups": 3,
                "mcpServers": {
                    "first": {"command": "a"},
                    "user-srv": {"type": "http", "url": "https://x", "headers": {"Authorization": "Bearer k"}},
                    "last": {"command": "z"},
                },
                "projects": {
                    crate::agent::claude_ext::claude_form(&repo): {
                        "allowedTools": [],
                        "mcpServers": {"local-srv": {"command": "l"}},
                    },
                },
            });
            std::fs::write(
                home.join(CONFIG),
                serde_json::to_string_pretty(&state).unwrap(),
            )
            .unwrap();
            std::fs::write(
                repo.join(".mcp.json"),
                json!({"mcpServers": {"proj-srv": {"command": "p"}}}).to_string(),
            )
            .unwrap();
            std::fs::write(
                home.join(".claude/plugins/installed_plugins.json"),
                json!({"plugins": {"posthog@official": [{"scope": "user"}]}}).to_string(),
            )
            .unwrap();
            Fixture { root, home, repo }
        }

        fn env(&self) -> Env {
            Env {
                home: self.home.clone(),
                file: self.root.join("data/context-fixes.json"),
                plugin: fake_plugin,
            }
        }

        fn config(&self) -> Vec<u8> {
            std::fs::read(self.home.join(CONFIG)).unwrap()
        }

        fn state(&self) -> Value {
            serde_json::from_slice(&self.config()).unwrap()
        }

        fn skill(&self, dir: &Path, name: &str) {
            let d = dir.join(".claude/skills").join(name);
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("SKILL.md"), format!("# {name}")).unwrap();
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn server(name: &str, plugin: Option<&str>) -> Fix {
        Fix::ServerOff {
            name: name.into(),
            plugin: plugin.map(str::to_string),
        }
    }

    #[test]
    fn a_server_off_in_a_folder_is_the_key_claude_reads_and_undo_restores_the_bytes() {
        let f = Fixture::new("folder");
        let env = f.env();
        let before = f.config();
        let key = crate::agent::claude_ext::claude_form(&f.repo);

        let r = env
            .apply(&server("user-srv", None), &f.repo, Reach::Folder, &[])
            .unwrap();
        assert_eq!(f.state()["projects"][&key][OFF], json!(["user-srv"]));
        let again = env
            .apply(&server("proj-srv", None), &f.repo, Reach::Folder, &[])
            .unwrap();
        // A `.mcp.json` server goes in the same list, as `/mcp` puts it.
        assert_eq!(
            f.state()["projects"][&key][OFF],
            json!(["user-srv", "proj-srv"])
        );
        assert_eq!(f.state()["numStartups"], 3, "the rest of the file is kept");
        assert!(
            env.apply(&server("user-srv", None), &f.repo, Reach::Folder, &[])
                .is_err(),
            "off already"
        );

        env.undo(&again.id).unwrap();
        env.undo(&r.id).unwrap();
        assert_eq!(
            String::from_utf8(f.config()).unwrap(),
            String::from_utf8(before).unwrap()
        );
        assert!(env.applied().is_empty());
    }

    fn git(dir: &Path, args: &[&str]) {
        let out = std::process::Command::new("git")
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "init.defaultBranch=main",
            ])
            .args(args)
            .current_dir(dir)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {out:?}");
    }

    #[test]
    fn a_server_off_in_a_project_is_kept_under_its_main_checkout_for_every_worktree() {
        let f = Fixture::new("worktrees");
        let env = f.env();
        // A repository with two environments.
        let main = f.root.join("main");
        std::fs::create_dir_all(main.join("src")).unwrap();
        git(&main, &["init", "-q"]);
        git(&main, &["commit", "-q", "--allow-empty", "-m", "first"]);
        git(&main, &["worktree", "add", "-q", "-b", "a", "../env-a"]);
        git(&main, &["worktree", "add", "-q", "-b", "b", "../env-b"]);
        let (env_a, env_b) = (f.root.join("env-a"), f.root.join("env-b"));
        std::fs::create_dir_all(env_a.join("deep")).unwrap();
        // Claude Code keys a worktree, and a folder in it, by the main checkout.
        assert_eq!(claude_project(&env_a), main);
        assert_eq!(claude_project(&env_a.join("deep")), main);
        assert_eq!(claude_project(&env_b), main);
        assert_eq!(claude_project(&main.join("src")), main);
        assert_eq!(claude_project(&f.repo), f.repo, "outside a repository");

        let state = json!({
            "mcpServers": {"user-srv": {"command": "u"}},
            "projects": {main.to_string_lossy(): {"allowedTools": []}},
        });
        let text = serde_json::to_string_pretty(&state).unwrap() + "\n";
        std::fs::write(f.home.join(CONFIG), &text).unwrap();

        // Applied from an environment's subfolder, with sessions in the other.
        let r = env
            .apply(
                &server("user-srv", None),
                &env_a.join("deep"),
                Reach::Folder,
                &[env_b.clone(), main.join("src")],
            )
            .unwrap();
        assert_eq!(r.folders, std::slice::from_ref(&main));
        let s = f.state();
        let projects = s["projects"].as_object().unwrap();
        assert_eq!(projects.len(), 1, "no entry per worktree: {projects:?}");
        assert_eq!(
            s["projects"][main.to_string_lossy().as_ref()][OFF],
            json!(["user-srv"])
        );

        f.env().undo(&r.id).unwrap();
        assert_eq!(String::from_utf8(f.config()).unwrap(), text);

        // A local server of the project is found from a worktree, under the main checkout.
        let state = json!({
            "mcpServers": {"srv": {"command": "user"}},
            "projects": {main.to_string_lossy(): {"mcpServers": {"srv": {"command": "local"}}}},
        });
        std::fs::write(f.home.join(CONFIG), state.to_string()).unwrap();
        env.apply(&server("srv", None), &env_b, Reach::Everywhere, &[])
            .unwrap();
        let s = f.state();
        assert!(s["projects"][main.to_string_lossy().as_ref()]["mcpServers"]["srv"].is_null());
        assert_eq!(
            s["mcpServers"]["srv"]["command"], "user",
            "the user one stays"
        );
    }

    #[test]
    fn a_server_in_the_home_folders_mcp_json_turns_off_per_project() {
        let f = Fixture::new("home-mcp");
        let env = f.env();
        // `~/.mcp.json`: Claude Code loads it for every project under the home folder.
        let home_mcp = f.home.join(".mcp.json");
        std::fs::write(
            &home_mcp,
            json!({"mcpServers": {"davinci-resolve": {"command": "d"}}}).to_string(),
        )
        .unwrap();
        let project = f.home.join("code/film");
        std::fs::create_dir_all(&project).unwrap();
        let before = f.config();
        let shared = std::fs::read(&home_mcp).unwrap();

        let r = env
            .apply(
                &server("davinci-resolve", None),
                &project,
                Reach::Folder,
                &[],
            )
            .unwrap();
        assert_eq!(
            f.state()["projects"][crate::agent::claude_ext::claude_key(&project).as_str()][OFF],
            json!(["davinci-resolve"])
        );
        // Everywhere would mean editing that shared file: refused, naming it.
        let e = env
            .apply(
                &server("davinci-resolve", None),
                &project,
                Reach::Everywhere,
                &[],
            )
            .unwrap_err()
            .to_string();
        assert!(e.contains(&home_mcp.display().to_string()), "{e}");
        env.undo(&r.id).unwrap();
        assert_eq!(f.config(), before);
        assert_eq!(std::fs::read(&home_mcp).unwrap(), shared, "never edited");
    }

    #[test]
    fn a_claude_ai_connector_turns_off_in_a_project() {
        let f = Fixture::new("connector");
        let env = f.env();
        let before = f.config();
        let r = env
            .apply(
                &server("claude.ai Meetings", None),
                &f.repo,
                Reach::Folder,
                &[],
            )
            .unwrap();
        assert_eq!(
            f.state()["projects"][crate::agent::claude_ext::claude_form(&f.repo).as_str()][OFF],
            json!(["claude.ai Meetings"])
        );
        env.undo(&r.id).unwrap();
        assert_eq!(f.config(), before);
    }

    #[test]
    fn a_folder_claude_never_saw_gets_an_entry_and_loses_it_on_undo() {
        let f = Fixture::new("new-project");
        let env = f.env();
        let before = f.config();
        let other = f.root.join("other");
        std::fs::create_dir_all(&other).unwrap();
        let r = env
            .apply(
                &server("plugin:linear:linear", None),
                &other,
                Reach::Folder,
                &[],
            )
            .unwrap();
        let key = crate::agent::claude_ext::claude_key(&other);
        assert_eq!(
            f.state()["projects"][key.as_str()][OFF],
            json!(["plugin:linear:linear"])
        );
        env.undo(&r.id).unwrap();
        assert_eq!(f.config(), before);
    }

    #[test]
    fn a_server_off_everywhere_keeps_its_config_to_put_back() {
        let f = Fixture::new("everywhere");
        let env = f.env();
        let before = f.config();
        let user = env
            .apply(&server("user-srv", None), &f.repo, Reach::Everywhere, &[])
            .unwrap();
        let local = env
            .apply(&server("local-srv", None), &f.repo, Reach::Everywhere, &[])
            .unwrap();
        let s = f.state();
        assert!(s["mcpServers"]["user-srv"].is_null());
        assert!(
            s["projects"][crate::agent::claude_ext::claude_form(&f.repo).as_str()]["mcpServers"]["local-srv"].is_null()
        );
        // Undo survives a restart: a new Env reads the record from disk.
        let restarted = f.env();
        assert_eq!(restarted.applied().len(), 2);
        restarted.undo(&user.id).unwrap();
        restarted.undo(&local.id).unwrap();
        assert_eq!(f.config(), before, "back in its place among the servers");
    }

    #[test]
    fn what_arakun_cant_remove_everywhere_says_where_to_go() {
        let f = Fixture::new("refuse");
        let env = f.env();
        let before = f.config();
        let e = env
            .apply(
                &server("claude.ai Gmail", None),
                &f.repo,
                Reach::Everywhere,
                &[],
            )
            .unwrap_err()
            .to_string();
        assert!(e.contains("Connectors"), "{e}");
        let e = env
            .apply(&server("proj-srv", None), &f.repo, Reach::Everywhere, &[])
            .unwrap_err()
            .to_string();
        assert!(e.contains(".mcp.json"), "{e}");
        assert!(
            env.apply(&server("managed", None), &f.repo, Reach::Everywhere, &[])
                .is_err()
        );
        assert_eq!(f.config(), before);
        assert!(env.applied().is_empty());
    }

    #[test]
    fn a_plugin_goes_off_by_its_id_and_comes_back_on() {
        let f = Fixture::new("plugin");
        let env = f.env();
        PLUGINS.with_borrow_mut(Vec::clear);
        let r = env
            .apply(
                &Fix::PluginOff {
                    id: "posthog".into(),
                },
                &f.repo,
                Reach::Folder,
                &[],
            )
            .unwrap();
        // A plugin's server everywhere turns the plugin off.
        let s = env
            .apply(
                &server("plugin:linear:linear", Some("linear@official")),
                &f.repo,
                Reach::Everywhere,
                &[],
            )
            .unwrap();
        env.undo(&r.id).unwrap();
        env.undo(&s.id).unwrap();
        assert_eq!(
            PLUGINS.with_borrow(Vec::clone),
            [
                ("posthog@official".to_string(), false),
                ("linear@official".to_string(), false),
                ("posthog@official".to_string(), true),
                ("linear@official".to_string(), true),
            ]
        );
    }

    #[test]
    fn skills_move_aside_and_back() {
        let f = Fixture::new("skills");
        let env = f.env();
        f.skill(&f.home, "loop");
        f.skill(&f.repo, "ship-pr");
        let fix = Fix::SkillsOff {
            names: vec!["loop".into(), "ship-pr".into(), "simplify".into()],
        };
        let r = env.apply(&fix, &f.repo, Reach::Folder, &[]).unwrap();
        assert!(!f.home.join(".claude/skills/loop").exists());
        assert!(f.home.join(".claude/skills-off/loop/SKILL.md").is_file());
        assert!(f.repo.join(".claude/skills-off/ship-pr/SKILL.md").is_file());
        // A built-in skill has no folder to move: it is skipped, with why.
        assert_eq!(r.skipped.len(), 1);
        assert_eq!(r.skipped[0].0, "simplify");
        // A personal skill goes off everywhere, a project one only there.
        assert_eq!(
            r.skills,
            [
                ("loop".to_string(), SkillScope::User),
                ("ship-pr".to_string(), SkillScope::Project)
            ]
        );
        let names = [
            "loop",
            "ship-pr",
            "simplify",
            "superpowers:tdd",
            "../skills/loop",
        ]
        .map(String::from);
        let before = scopes_in(&f.home, &names, &f.repo);
        assert_eq!(before[2].1, SkillScope::Unknown);
        assert_eq!(before[3].1, SkillScope::Plugin);
        assert_eq!(before[4].1, SkillScope::Unknown, "not a skill's name");
        env.undo(&r.id).unwrap();
        assert!(f.home.join(".claude/skills/loop/SKILL.md").is_file());
        assert!(f.repo.join(".claude/skills/ship-pr/SKILL.md").is_file());
        assert!(!f.home.join(".claude/skills-off/loop").exists());
    }

    #[test]
    fn a_plugins_skills_are_refused_and_point_at_the_plugin() {
        let f = Fixture::new("plugin-skill");
        let env = f.env();
        let fix = Fix::SkillsOff {
            names: vec!["superpowers:brainstorming".into()],
        };
        let e = env
            .apply(&fix, &f.repo, Reach::Folder, &[])
            .unwrap_err()
            .to_string();
        assert!(e.contains("superpowers plugin"), "{e}");
        assert!(env.applied().is_empty());
    }

    #[test]
    fn a_skill_is_never_moved_over_another() {
        let f = Fixture::new("skill-clash");
        let env = f.env();
        f.skill(&f.home, "loop");
        std::fs::create_dir_all(f.home.join(".claude/skills-off/loop")).unwrap();
        let fix = Fix::SkillsOff {
            names: vec!["loop".into()],
        };
        assert!(env.apply(&fix, &f.repo, Reach::Folder, &[]).is_err());
        assert!(f.home.join(".claude/skills/loop/SKILL.md").is_file());
    }

    #[test]
    fn installed_knows_plugin_ids_and_skills() {
        let f = Fixture::new("installed");
        f.skill(&f.home, "loop");
        f.skill(&f.repo, "ship-pr");
        std::fs::create_dir_all(f.home.join(".claude/skills/not-a-skill")).unwrap();
        let i = installed_in(&f.home, std::slice::from_ref(&f.repo));
        assert_eq!(i.plugin_id("posthog"), "posthog@official");
        assert_eq!(i.plugin_id("unknown"), "unknown");
        assert_eq!(
            i.skills.iter().map(String::as_str).collect::<Vec<_>>(),
            ["loop", "ship-pr"]
        );
    }

    #[test]
    fn a_kept_config_never_shows_in_debug() {
        let undo = Undo::Restore {
            file: PathBuf::from("/h/.claude.json"),
            project: None,
            name: "srv".into(),
            index: 0,
            config: json!({"headers": {"Authorization": "Bearer lin_api_secret"}}),
        };
        let shown = format!("{undo:?}");
        assert!(
            !shown.contains("lin_api_secret") && shown.contains("srv"),
            "{shown}"
        );
    }

    #[test]
    fn fixes_read_as_json() {
        let v = serde_json::to_value(server("doop", None)).unwrap();
        assert_eq!(
            v,
            json!({"action": "server_off", "name": "doop", "plugin": null})
        );
        assert_eq!(
            serde_json::to_value(Fix::SubagentModel {
                model: "sonnet".into(),
            })
            .unwrap(),
            json!({"action": "subagent_model", "model": "sonnet"})
        );
        assert_eq!(
            serde_json::to_value(Fix::None).unwrap(),
            json!({"action": "none"})
        );
    }

    #[test]
    fn subagent_model_sets_and_undoes_in_settings_json() {
        let f = Fixture::new("subagent-model");
        let env = f.env();
        let settings = f.home.join(".claude/settings.json");

        // Works when settings.json does not exist yet and removes it on undo.
        let fix = Fix::SubagentModel {
            model: "sonnet".into(),
        };
        let rec = env.apply(&fix, &f.repo, Reach::Everywhere, &[]).unwrap();
        let doc: Value =
            serde_json::from_str(&std::fs::read_to_string(&settings).unwrap()).unwrap();
        assert_eq!(doc["env"]["CLAUDE_CODE_SUBAGENT_MODEL"], "sonnet");
        assert_eq!(
            installed_in(&f.home, &[]).subagent_model.as_deref(),
            Some("sonnet")
        );
        env.undo(&rec.id).unwrap();
        assert!(!settings.exists());

        // Preserves existing settings and restores previous value on undo.
        std::fs::create_dir_all(settings.parent().unwrap()).unwrap();
        std::fs::write(
            &settings,
            "{\n  \"model\": \"opus\",\n  \"env\": {\n    \"CLAUDE_CODE_SUBAGENT_MODEL\": \"opus\"\n  }\n}\n",
        )
        .unwrap();
        let rec = env.apply(&fix, &f.repo, Reach::Everywhere, &[]).unwrap();
        let doc: Value =
            serde_json::from_str(&std::fs::read_to_string(&settings).unwrap()).unwrap();
        assert_eq!(doc["model"], "opus");
        assert_eq!(doc["env"]["CLAUDE_CODE_SUBAGENT_MODEL"], "sonnet");
        env.undo(&rec.id).unwrap();
        let doc: Value =
            serde_json::from_str(&std::fs::read_to_string(&settings).unwrap()).unwrap();
        assert_eq!(doc["model"], "opus");
        assert_eq!(doc["env"]["CLAUDE_CODE_SUBAGENT_MODEL"], "opus");
    }

    #[test]
    fn subagent_model_undo_leaves_a_changed_value_alone() {
        let f = Fixture::new("subagent-model-conflict");
        let env = f.env();
        let settings = f.home.join(".claude/settings.json");
        let fix = Fix::SubagentModel {
            model: "sonnet".into(),
        };
        let rec = env.apply(&fix, &f.repo, Reach::Everywhere, &[]).unwrap();
        let edited = "{\"env\": {\"CLAUDE_CODE_SUBAGENT_MODEL\": \"haiku\"}}\n";
        std::fs::write(&settings, edited).unwrap();
        let err = env.undo(&rec.id).unwrap_err().to_string();
        assert!(err.contains("has changed"), "{err}");
        assert_eq!(std::fs::read_to_string(&settings).unwrap(), edited);

        // The record stays, so a later undo can still run once the value matches.
        std::fs::write(
            &settings,
            "{\"env\": {\"CLAUDE_CODE_SUBAGENT_MODEL\": \"sonnet\"}}\n",
        )
        .unwrap();
        env.undo(&rec.id).unwrap();
    }

    #[test]
    fn a_file_of_every_release_loads_in_full() {
        crate::stored::tests::every_release_as::<Vec<FixRecord>>("context-fixes.json");
    }
}
