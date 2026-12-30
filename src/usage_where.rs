//! Where a Claude Code session's tokens go, from its transcript: what loads
//! with every message (skills, MCP servers, CLAUDE.md files, hook output), what
//! the session called, how full its context got and which tool results filled
//! it. [`report`] ranks what to fix first.
//!
//! Most of a bill is input, and most input is the setup each message carries
//! again. Claude Code writes that setup into the transcript as attachments
//! (`skill_listing`, `mcp_instructions_delta`, `deferred_tools_delta`,
//! `instructions`, `hook_additional_context`) and the tool list as an
//! `api-request-shape` line, so their sizes can be measured, not guessed.
//!
//! Every number is an estimate: about four bytes a token. Droid and Devin
//! don't log this detail, so only Claude Code is read. Files are read only:
//! nothing is sent anywhere and the setup is never changed here. Each finding
//! and item carries a [`Fix`]; [`crate::agent::context_fix`] applies and
//! undoes it when the person asks.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::{BufRead as _, BufReader};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

use serde::Serialize;
use serde_json::Value;

pub use crate::agent::context_fix::Fix;
use crate::agent::context_fix::Installed;
use crate::agent::ledger::{ToolUse, tool_key};
use crate::t;

/// About four bytes a token, as `arakun usage tools` counts.
fn tokens(bytes: u64) -> u64 {
    bytes.div_ceil(4)
}

/// A piece of setup that loads with every message.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Skill,
    /// An MCP server: its instructions and tools.
    Server,
    /// A CLAUDE.md or a file it imports.
    File,
    /// What a hook added to the session.
    Hook,
}

/// What one transcript says about its session.
#[derive(Clone, Debug, Default, PartialEq)]
struct Session {
    id: String,
    cwd: PathBuf,
    title: String,
    model: String,
    /// Unix seconds of the first response.
    at: u64,
    responses: u64,
    /// Context tokens of the first response: what the session sent before
    /// the task got going.
    first: u64,
    /// The most context tokens one response read.
    peak: u64,
    /// Context tokens of every response together.
    context: u64,
    /// Context tokens of each response, in order, thinned to [`CURVE`] points.
    curve: Vec<u64>,
    /// Bytes of each piece of setup that loaded, keyed by kind and name.
    loaded: BTreeMap<(Kind, String), u64>,
    /// Calls to each skill or server.
    used: BTreeMap<(Kind, String), u64>,
    /// Bytes each tool's results put in the context, by [`tool_key`].
    tools: BTreeMap<String, ToolUse>,
    /// Token use of subagents spawned by this session.
    subagents: Subagents,
}

impl Session {
    fn load(&mut self, kind: Kind, name: &str, bytes: u64) {
        let slot = self.loaded.entry((kind, name.to_string())).or_default();
        // A listing sent again (after a compaction) replaces the first.
        *slot = (*slot).max(bytes);
    }

    fn add(&mut self, kind: Kind, name: &str, bytes: u64) {
        *self.loaded.entry((kind, name.to_string())).or_default() += bytes;
    }

    fn call(&mut self, kind: Kind, name: &str) {
        *self.used.entry((kind, name.to_string())).or_default() += 1;
    }
}

/// How Claude Code names a server's tools: `mcp__<server>__<tool>`, with
/// what is not a letter, digit, `_` or `-` turned into `_`.
fn server_key(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// The server of an `mcp__<server>__<tool>` name.
fn tool_server(tool: &str) -> Option<&str> {
    tool.strip_prefix("mcp__")?.split("__").next()
}

/// The plugin a skill or server comes with: `plugin:skill` for a skill,
/// `plugin:<plugin>:<server>` for a server.
fn plugin_of(kind: &Kind, name: &str) -> Option<String> {
    match kind {
        Kind::Skill => name.split_once(':').map(|(p, _)| p.to_string()),
        Kind::Server => {
            let rest = name.strip_prefix("plugin:")?;
            rest.split_once(':').map(|(p, _)| p.to_string())
        }
        Kind::File | Kind::Hook => None,
    }
}

/// The skills of a `skill_listing`: one `- name: description` line each,
/// with the bytes the line costs. Names alone (`- name`) are listed too.
fn listed_skills(listing: &str) -> Vec<(String, u64)> {
    let mut out: Vec<(String, u64)> = Vec::new();
    for line in listing.lines() {
        if let Some(entry) = line.strip_prefix("- ") {
            let name = entry.split_once(": ").map_or(entry, |(n, _)| n).trim();
            if !name.is_empty() && !name.contains(' ') {
                out.push((name.to_string(), line.len() as u64 + 1));
                continue;
            }
        }
        // A description that runs on to the next line belongs to the last skill.
        if let Some(last) = out.last_mut() {
            last.1 += line.len() as u64 + 1;
        }
    }
    out
}

/// Replaces multi-kilobyte base64 `"data":"..."` payloads inside image tool
/// results with `""` before JSON parsing: `result_bytes` scores every image as
/// a fixed 6,000 bytes, so decoding megabytes of base64 wastes CPU and RAM.
fn strip_base64_data(line: &str) -> std::borrow::Cow<'_, str> {
    if line.len() <= 32_768 || !line.contains("\"type\":\"image\"") {
        return std::borrow::Cow::Borrowed(line);
    }
    let needle = "\"data\":\"";
    let mut out = String::with_capacity(4096);
    let mut rest = line;
    while let Some(at) = rest.find(needle) {
        let value_start = at + needle.len();
        out.push_str(&rest[..value_start]);
        let after = &rest[value_start..];
        let mut end = None;
        let bytes = after.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'\\' {
                i += 2;
                continue;
            }
            if bytes[i] == b'"' {
                end = Some(i);
                break;
            }
            i += 1;
        }
        let Some(end) = end else {
            out.push_str(after);
            return std::borrow::Cow::Owned(out);
        };
        if end < 1024 {
            out.push_str(&after[..end]);
        }
        out.push('"');
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    std::borrow::Cow::Owned(out)
}

/// The bytes a tool result puts in the context. An image costs about what
/// 1500 tokens of text do.
fn result_bytes(content: &Value) -> u64 {
    match content {
        Value::String(s) => s.len() as u64,
        Value::Array(blocks) => blocks
            .iter()
            .map(|b| match b["type"].as_str() {
                Some("text") => b["text"].as_str().map_or(0, |t| t.len() as u64),
                Some("image") => 6000,
                _ => b.to_string().len() as u64,
            })
            .sum(),
        _ => 0,
    }
}

/// Reads one transcript. Lines are checked for a marker before they are
/// parsed: most of a transcript is lines the report does not need.
fn read_session(path: &Path) -> Option<Session> {
    let file = std::fs::File::open(path).ok()?;
    let mut s = Session::default();
    // Tool call id → the key its result counts under.
    let mut calls: HashMap<String, String> = HashMap::new();
    let mut seen: HashSet<String> = HashSet::new();
    let (mut custom, mut ai) = (None, None);
    let mut buf = Vec::new();
    let mut reader = BufReader::new(file);
    loop {
        buf.clear();
        match reader.read_until(b'\n', &mut buf) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let Ok(line) = std::str::from_utf8(&buf) else {
            continue;
        };
        let line = line.trim_end();
        let wanted = line.contains("\"usage\"")
            || line.contains("\"tool_use\"")
            || line.contains("\"tool_result\"")
            || line.contains("<command-name>")
            || line.contains("\"api-request-shape\"")
            || line.contains("-title\"")
            || (line.contains("\"attachment\"")
                && [
                    "skill_listing",
                    "mcp_instructions_delta",
                    "deferred_tools_delta",
                    "\"instructions\"",
                    "hook_additional_context",
                ]
                .iter()
                .any(|t| line.contains(t)));
        if !wanted {
            continue;
        }
        let cleaned = strip_base64_data(line);
        let Ok(v) = serde_json::from_str::<Value>(&cleaned) else {
            continue;
        };
        if s.id.is_empty()
            && let Some(id) = v["sessionId"].as_str()
        {
            s.id = id.to_string();
        }
        if s.cwd.as_os_str().is_empty()
            && let Some(cwd) = v["cwd"].as_str()
        {
            s.cwd = PathBuf::from(cwd);
        }
        match v["type"].as_str().unwrap_or_default() {
            "custom-title" => custom = v["customTitle"].as_str().map(str::to_string),
            "ai-title" => ai = v["aiTitle"].as_str().map(str::to_string),
            "api-request-shape" => {
                for t in v["shape"]["tools"].as_array().into_iter().flatten() {
                    let name = t["name"].as_str().unwrap_or_default();
                    if let Some(server) = tool_server(name)
                        && t["defer_loading"].as_bool() != Some(true)
                    {
                        s.load(
                            Kind::Server,
                            &format!("{server}\u{0}{name}"),
                            t.to_string().len() as u64,
                        );
                    }
                }
            }
            "attachment" => read_attachment(&mut s, &v["attachment"]),
            "assistant" => {
                let m = &v["message"];
                for b in m["content"].as_array().into_iter().flatten() {
                    if b["type"].as_str() != Some("tool_use") {
                        continue;
                    }
                    let name = b["name"].as_str().unwrap_or_default();
                    let id = b["id"].as_str().unwrap_or_default();
                    let key = if name == "Bash" {
                        tool_key("bash", b["input"]["command"].as_str())
                    } else {
                        name.to_string()
                    };
                    calls.insert(id.to_string(), key);
                    if name == "Skill"
                        && let Some(skill) = b["input"]["skill"].as_str()
                    {
                        s.call(Kind::Skill, skill);
                    } else if let Some(server) = tool_server(name) {
                        s.call(Kind::Server, server);
                    }
                }
                let u = &m["usage"];
                let model = m["model"].as_str().unwrap_or_default();
                if !u.is_object() || model.is_empty() || model.starts_with('<') {
                    continue;
                }
                let key = format!(
                    "{}:{}",
                    m["id"].as_str().unwrap_or_default(),
                    v["requestId"].as_str().unwrap_or_default()
                );
                if !seen.insert(key) {
                    continue;
                }
                let n = |k: &str| u[k].as_u64().unwrap_or(0);
                let context = n("input_tokens")
                    + n("cache_read_input_tokens")
                    + n("cache_creation_input_tokens");
                if s.responses == 0 {
                    s.first = context;
                    s.at = v["timestamp"]
                        .as_str()
                        .and_then(crate::account::parse_rfc3339)
                        .unwrap_or(0);
                }
                s.responses += 1;
                s.peak = s.peak.max(context);
                s.context += context;
                s.curve.push(context);
                s.model = model.to_string();
            }
            "user" => {
                for b in v["message"]["content"].as_array().into_iter().flatten() {
                    match b["type"].as_str() {
                        Some("tool_result") => {
                            let id = b["tool_use_id"].as_str().unwrap_or_default();
                            let key = calls.get(id).cloned().unwrap_or_else(|| "other".into());
                            s.tools.entry(key).or_default().add(ToolUse {
                                calls: 1,
                                bytes: result_bytes(&b["content"]),
                            });
                        }
                        Some("text") => slash_skills(&mut s, b["text"].as_str()),
                        _ => {}
                    }
                }
                slash_skills(&mut s, v["message"]["content"].as_str());
            }
            _ => {}
        }
    }
    if s.responses == 0 {
        return None;
    }
    s.title = custom.or(ai).unwrap_or_default();
    s.curve = thin(&s.curve, CURVE);
    Some(s)
}

/// Points a session's context curve keeps: enough for a sparkline.
const CURVE: usize = 64;

/// `v` in at most `n` points, each the largest of its stretch, so a peak
/// stays in.
fn thin(v: &[u64], n: usize) -> Vec<u64> {
    if v.len() <= n || n == 0 {
        return v.to_vec();
    }
    (0..n)
        .map(|i| {
            let (from, to) = (i * v.len() / n, (i + 1) * v.len() / n);
            v[from..to.max(from + 1)].iter().copied().max().unwrap_or(0)
        })
        .collect()
}

/// A skill run as a slash command (`/ship-pr`) is a use too.
fn slash_skills(s: &mut Session, text: Option<&str>) {
    let Some(text) = text else { return };
    for part in text.split("<command-name>").skip(1) {
        if let Some((name, _)) = part.split_once("</command-name>") {
            // Built-in commands (`/model`) count too, but match no skill.
            s.call(Kind::Skill, name.trim().trim_start_matches('/'));
        }
    }
}

fn read_attachment(s: &mut Session, a: &Value) {
    match a["type"].as_str().unwrap_or_default() {
        "skill_listing" => {
            for (name, bytes) in listed_skills(a["content"].as_str().unwrap_or_default()) {
                s.load(Kind::Skill, &name, bytes);
            }
        }
        "mcp_instructions_delta" => {
            let names = a["addedNames"].as_array().into_iter().flatten();
            let blocks = a["addedBlocks"].as_array().into_iter().flatten();
            for (name, block) in names.zip(blocks) {
                let (Some(name), Some(block)) = (name.as_str(), block.as_str()) else {
                    continue;
                };
                s.load(Kind::Server, name, block.len() as u64);
            }
        }
        "deferred_tools_delta" => {
            // A deferred tool costs its name in the list until it is loaded.
            for name in a["addedNames"].as_array().into_iter().flatten() {
                let Some(name) = name.as_str() else { continue };
                if let Some(server) = tool_server(name) {
                    s.load(
                        Kind::Server,
                        &format!("{server}\u{0}{name}"),
                        name.len() as u64 + 2,
                    );
                }
            }
        }
        "instructions" => {
            for f in a["files"].as_array().into_iter().flatten() {
                let (Some(path), Some(content)) = (f["path"].as_str(), f["content"].as_str())
                else {
                    continue;
                };
                s.load(Kind::File, path, content.len() as u64);
            }
        }
        "hook_additional_context" => {
            let bytes = match &a["content"] {
                Value::Array(parts) => parts
                    .iter()
                    .filter_map(Value::as_str)
                    .map(|p| p.len() as u64)
                    .sum(),
                Value::String(p) => p.len() as u64,
                _ => 0,
            };
            s.add(Kind::Hook, "hooks", bytes);
        }
        _ => {}
    }
}

/// A server's instructions are keyed by its name (`plugin:linear:linear`),
/// its tools by `<server key>\0<tool>`. Folds the tools into the server, so
/// one entry holds what the server costs.
fn fold_servers(s: &mut Session) {
    let names: HashMap<String, String> = s
        .loaded
        .keys()
        .filter(|(k, n)| *k == Kind::Server && !n.contains('\u{0}'))
        .map(|(_, n)| (server_key(n), n.clone()))
        .collect();
    let tools: Vec<((Kind, String), u64)> = s
        .loaded
        .iter()
        .filter(|((k, n), _)| *k == Kind::Server && n.contains('\u{0}'))
        .map(|(k, b)| (k.clone(), *b))
        .collect();
    for ((kind, name), bytes) in tools {
        s.loaded.remove(&(kind, name.clone()));
        let key = name.split('\u{0}').next().unwrap_or_default();
        let server = names.get(key).cloned().unwrap_or_else(|| key.to_string());
        s.add(Kind::Server, &server, bytes);
    }
    let used: Vec<((Kind, String), u64)> = s
        .used
        .iter()
        .filter(|((k, _), _)| *k == Kind::Server)
        .map(|(k, n)| (k.clone(), *n))
        .collect();
    for ((kind, key), n) in used {
        if let Some(server) = names.get(&key)
            && *server != key
        {
            s.used.remove(&(kind.clone(), key));
            *s.used.entry((kind, server.clone())).or_default() += n;
        }
    }
}

/// The context window of a model, as far as the transcript lets one tell: it
/// does not record it. Claude 5 models have a million tokens, others 200k,
/// and a session that read more than 200k had the larger one.
fn window(model: &str, peak: u64) -> u64 {
    let large = ["opus", "sonnet", "fable"]
        .iter()
        .any(|m| model.contains(m))
        && !["-3-", "-4-", "-3", "-4"].iter().any(|v| model.contains(v));
    if large || peak > 200_000 {
        1_000_000
    } else {
        200_000
    }
}

/// One project's first messages.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Project {
    /// The repository's main checkout, or the folder outside a repository.
    pub cwd: PathBuf,
    pub sessions: u64,
    /// The median first-message size, in tokens.
    pub first: u64,
    /// The folders its sessions ran in (worktrees, subfolders), each once:
    /// what to pass `context_fix::apply_with`, so a folder outside a repository counts too.
    pub folders: Vec<PathBuf>,
}

/// A piece of setup across the scanned sessions.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Setup {
    pub kind: Kind,
    pub name: String,
    /// The plugin it comes with, if any.
    pub plugin: Option<String>,
    /// Tokens it adds to each message (the largest seen).
    pub tokens: u64,
    /// Sessions it loaded in.
    pub sessions: u64,
    /// Sessions that called it (skills and servers).
    pub used_in: u64,
    pub calls: u64,
    /// Tokens it took across the sessions: its size times their messages.
    pub total: u64,
    /// Unix seconds: when the last session that called it started.
    pub last_used: Option<u64>,
    /// The projects ([`Project::cwd`]) whose sessions loaded it.
    pub projects: Vec<PathBuf>,
}

impl Setup {
    /// Files and hooks are not called; only a skill or a server can go unused.
    pub fn unused(&self) -> bool {
        matches!(self.kind, Kind::Skill | Kind::Server) && self.calls == 0
    }
}

/// One session's peak context.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Peak {
    pub session: String,
    pub title: String,
    pub cwd: PathBuf,
    pub model: String,
    pub peak: u64,
    /// The context window it is measured against (an estimate).
    pub window: u64,
}

impl Peak {
    pub fn share(&self) -> f64 {
        self.peak as f64 / self.window.max(1) as f64
    }
}

/// A tool's results across the sessions.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Tool {
    pub tool: String,
    pub calls: u64,
    pub tokens: u64,
}

/// Token use of subagents spawned by one or more sessions.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Subagents {
    /// Subagent transcripts spawned.
    pub count: u64,
    /// Assistant responses across those subagents.
    pub messages: u64,
    /// Total input context tokens across those subagents.
    pub context: u64,
    /// Subagent responses that ran on an Opus model.
    pub opus_messages: u64,
    /// Input context tokens of subagent responses that ran on Opus.
    pub opus_context: u64,
}

impl Subagents {
    fn add(&mut self, other: &Subagents) {
        self.count += other.count;
        self.messages += other.messages;
        self.context += other.context;
        self.opus_messages += other.opus_messages;
        self.opus_context += other.opus_context;
    }
}

/// What a finding suggests opening. Arakun opens the place; the person
/// makes the change.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case", tag = "open", content = "path")]
pub enum Place {
    /// A file, such as a CLAUDE.md.
    File(PathBuf),
    /// Claude Code's plugins.
    Plugins,
    /// Claude Code's MCP servers.
    Servers,
    /// Claude Code's skills.
    Skills,
    Nothing,
}

/// One thing to fix, with what it costs.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Finding {
    pub title: String,
    pub suggestion: String,
    pub place: Place,
    /// Tokens it took across the scanned sessions.
    pub tokens: u64,
    /// What Arakun can change for it, through [`crate::agent::context_fix::apply`].
    pub fix: Fix,
    /// The projects ([`Project::cwd`]) it comes from; empty when it is about
    /// sessions, not setup.
    pub projects: Vec<PathBuf>,
}

/// Where the tokens of the scanned sessions went.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Report {
    pub sessions: u64,
    pub messages: u64,
    /// Every input token the sessions read.
    pub context: u64,
    pub projects: Vec<Project>,
    pub setup: Vec<Setup>,
    pub peaks: Vec<Peak>,
    /// Sessions whose context passed half its window.
    pub past_half: u64,
    pub tools: Vec<Tool>,
    pub subagents: Subagents,
    pub findings: Vec<Finding>,
    /// What was installed when it was made, so fixes name what can change.
    #[serde(skip)]
    pub installed: Installed,
    /// Sessions each plugin (short name) loaded something in.
    #[serde(skip)]
    plugin_sessions: BTreeMap<String, u64>,
}

impl Report {
    /// The folders the sessions of `project` ([`Project::cwd`]) ran in.
    pub fn folders_of(&self, project: &Path) -> &[PathBuf] {
        self.projects
            .iter()
            .find(|p| p.cwd == project)
            .map_or(&[], |p| p.folders.as_slice())
    }
}

/// `into`, with what `from` has that it lacks.
fn join(into: &mut Vec<PathBuf>, from: &[PathBuf]) {
    for p in from {
        if !into.contains(p) {
            into.push(p.clone());
        }
    }
    into.sort();
}

struct Cached {
    modified: Option<SystemTime>,
    len: u64,
    session: Option<Session>,
}

struct CachedSubagent {
    modified: Option<SystemTime>,
    len: u64,
    usage: Option<Subagents>,
}

static CACHE: Mutex<Option<HashMap<PathBuf, Cached>>> = Mutex::new(None);
static SUBAGENT_CACHE: Mutex<Option<HashMap<PathBuf, CachedSubagent>>> = Mutex::new(None);

/// Reads usage totals from one subagent transcript. Only lines carrying
/// assistant usage are parsed.
fn read_subagent(path: &Path) -> Option<Subagents> {
    let file = std::fs::File::open(path).ok()?;
    let mut sub = Subagents::default();
    let mut seen: HashSet<String> = HashSet::new();
    let mut buf = Vec::new();
    let mut reader = BufReader::new(file);
    loop {
        buf.clear();
        match reader.read_until(b'\n', &mut buf) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let Ok(line) = std::str::from_utf8(&buf) else {
            continue;
        };
        if !line.contains("\"usage\"") {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(line.trim_end()) else {
            continue;
        };
        if v["type"].as_str() != Some("assistant") {
            continue;
        }
        let m = &v["message"];
        let u = &m["usage"];
        let model = m["model"].as_str().unwrap_or_default();
        if !u.is_object() || model.is_empty() || model.starts_with('<') {
            continue;
        }
        let key = format!(
            "{}:{}",
            m["id"].as_str().unwrap_or_default(),
            v["requestId"].as_str().unwrap_or_default()
        );
        if !seen.insert(key) {
            continue;
        }
        let n = |k: &str| u[k].as_u64().unwrap_or(0);
        let context =
            n("input_tokens") + n("cache_read_input_tokens") + n("cache_creation_input_tokens");
        sub.messages += 1;
        sub.context += context;
        if model.to_ascii_lowercase().contains("opus") {
            sub.opus_messages += 1;
            sub.opus_context += context;
        }
    }
    if sub.messages == 0 {
        return None;
    }
    sub.count = 1;
    Some(sub)
}

/// Runs `f` over `items` across worker threads (capped by available cores).
fn par_map<T: Send + Sync, R: Send>(items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    if items.len() <= 2 {
        return items.iter().map(&f).collect();
    }
    let workers = std::thread::available_parallelism()
        .map(usize::from)
        .unwrap_or(4)
        .min(items.len());
    let chunk = items.len().div_ceil(workers);
    std::thread::scope(|s| {
        let handles: Vec<_> = items
            .chunks(chunk)
            .map(|part| s.spawn(|| part.iter().map(&f).collect::<Vec<R>>()))
            .collect();
        let mut out = Vec::with_capacity(items.len());
        for h in handles {
            out.extend(h.join().unwrap_or_default());
        }
        out
    })
}

/// Lists subagent `.jsonl` files under `<session_stem>/subagents/`.
fn subagent_files(session_path: &Path) -> Vec<PathBuf> {
    let dir = session_path.with_extension("").join("subagents");
    std::fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "jsonl"))
        .collect()
}

/// The sessions of Claude Code's transcripts. Subagents' transcripts are
/// rolled up under their parent session so they don't duplicate its id or
/// distort its setup counts.
fn sessions(root: &Path) -> Vec<Session> {
    cached(root, |cache| {
        cache.values().filter_map(|c| c.session.clone()).collect()
    })
}

/// Brings the cache up to date with the transcripts in `root`, and hands it
/// to `f`: only the transcripts that changed are read again, in parallel.
fn cached<T>(root: &Path, f: impl FnOnce(&HashMap<PathBuf, Cached>) -> T) -> T {
    let mut files: Vec<PathBuf> = Vec::new();
    for dir in std::fs::read_dir(root).into_iter().flatten().flatten() {
        for f in std::fs::read_dir(dir.path())
            .into_iter()
            .flatten()
            .flatten()
        {
            let p = f.path();
            if p.extension().is_some_and(|x| x == "jsonl") {
                files.push(p);
            }
        }
    }
    let mut slot = CACHE.lock().unwrap();
    let cache = slot.get_or_insert_with(HashMap::new);
    let mut sub_slot = SUBAGENT_CACHE.lock().unwrap();
    let sub_cache = sub_slot.get_or_insert_with(HashMap::new);
    let present: HashSet<&PathBuf> = files.iter().collect();
    cache.retain(|p, _| present.contains(p));

    let mut dirty_parents: Vec<(PathBuf, Option<SystemTime>, u64)> = Vec::new();
    let mut subs_by_parent: Vec<(PathBuf, Vec<PathBuf>)> = Vec::new();
    let mut present_subs: HashSet<PathBuf> = HashSet::new();
    let mut dirty_subs: Vec<(PathBuf, Option<SystemTime>, u64)> = Vec::new();

    for file in &files {
        let Ok(meta) = std::fs::metadata(file) else {
            continue;
        };
        let modified = meta.modified().ok();
        let unchanged = cache
            .get(file)
            .is_some_and(|c| c.modified == modified && c.len == meta.len());
        if !unchanged {
            dirty_parents.push((file.clone(), modified, meta.len()));
        }
        let sfiles = subagent_files(file);
        for sf in &sfiles {
            if !present_subs.insert(sf.clone()) {
                continue;
            }
            let Ok(smeta) = std::fs::metadata(sf) else {
                continue;
            };
            let smod = smeta.modified().ok();
            let s_unchanged = sub_cache
                .get(sf)
                .is_some_and(|c| c.modified == smod && c.len == smeta.len());
            if !s_unchanged {
                dirty_subs.push((sf.clone(), smod, smeta.len()));
            }
        }
        if !sfiles.is_empty() {
            subs_by_parent.push((file.clone(), sfiles));
        }
    }

    let parsed_parents = par_map(&dirty_parents, |(file, modified, len)| {
        let session = read_session(file).map(|mut s| {
            fold_servers(&mut s);
            s
        });
        (
            file.clone(),
            Cached {
                modified: *modified,
                len: *len,
                session,
            },
        )
    });
    for (file, entry) in parsed_parents {
        cache.insert(file, entry);
    }

    let parsed_subs = par_map(&dirty_subs, |(sf, modified, len)| {
        (
            sf.clone(),
            CachedSubagent {
                modified: *modified,
                len: *len,
                usage: read_subagent(sf),
            },
        )
    });
    for (sf, entry) in parsed_subs {
        sub_cache.insert(sf, entry);
    }
    sub_cache.retain(|p, _| present_subs.contains(p));

    for entry in cache.values_mut() {
        if let Some(s) = &mut entry.session {
            s.subagents = Subagents::default();
        }
    }
    for (parent, sfiles) in subs_by_parent {
        if let Some(Some(s)) = cache.get_mut(&parent).map(|c| &mut c.session) {
            let mut total = Subagents::default();
            for sf in sfiles {
                if let Some(u) = sub_cache.get(&sf).and_then(|c| c.usage.as_ref()) {
                    total.add(u);
                }
            }
            s.subagents = total;
        }
    }
    f(cache)
}

fn root() -> PathBuf {
    crate::platform::home().join(".claude/projects")
}

/// What is installed for these sessions' folders.
fn installed_for<'a>(sessions: impl IntoIterator<Item = &'a Session>) -> Installed {
    let cwds: BTreeSet<PathBuf> = sessions.into_iter().map(|s| s.cwd.clone()).collect();
    crate::agent::context_fix::installed(&cwds.into_iter().collect::<Vec<_>>())
}

/// Where the tokens of the Claude Code sessions since `since` (Unix seconds)
/// went. Blocking: run it off the main thread.
pub fn scan(since: u64) -> Report {
    let all = sessions(&root());
    let recent: Vec<&Session> = all.iter().filter(|s| s.at >= since).collect();
    let installed = installed_for(recent.iter().copied());
    let r = report(recent, installed, WORTH);
    *LAST.lock().unwrap_or_else(|e| e.into_inner()) = Some(Last {
        since,
        at: std::time::Instant::now(),
        report: std::sync::Arc::new(r.clone()),
    });
    r
}

/// The last report [`scan`] made, so a second view (the Usage tab and the
/// Marketplace) shows it instead of scanning again.
struct Last {
    since: u64,
    at: std::time::Instant,
    report: std::sync::Arc<Report>,
}

static LAST: Mutex<Option<Last>> = Mutex::new(None);

/// The last report [`scan`] made, with the `since` it was made for, if it is
/// younger than `max_age`.
pub fn recent(max_age: std::time::Duration) -> Option<(u64, std::sync::Arc<Report>)> {
    let last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    last.as_ref()
        .filter(|l| l.at.elapsed() < max_age)
        .map(|l| (l.since, l.report.clone()))
}

fn median(mut v: Vec<u64>) -> u64 {
    v.sort_unstable();
    v.get(v.len() / 2).copied().unwrap_or(0)
}

/// A finding is worth showing when it took at least this many tokens.
const WORTH: u64 = 100_000;
/// The same for one session's own findings.
#[allow(dead_code)] // The Usage and Marketplace views stacked on this call it.
const SESSION_WORTH: u64 = 10_000;
/// A file is worth splitting from this many tokens.
const LARGE_FILE: u64 = 2_500;

/// The main checkout of the repository `path` is in. A worktree's `.git` is
/// a file naming `<main>/.git/worktrees/<name>`, so each environment of one
/// project counts as that project, and its files as the main checkout's.
fn repo_of(path: &Path) -> Option<PathBuf> {
    for dir in path.ancestors() {
        let git = dir.join(".git");
        let Ok(meta) = std::fs::metadata(&git) else {
            continue;
        };
        if meta.is_dir() {
            return Some(dir.to_path_buf());
        }
        let text = std::fs::read_to_string(&git).ok()?;
        let gitdir = Path::new(text.strip_prefix("gitdir:")?.trim());
        let main = gitdir
            .ancestors()
            .find(|a| a.file_name().is_some_and(|n| n == ".git"))?
            .parent()?;
        return Some(main.to_path_buf());
    }
    None
}

/// Puts a path in a worktree in its main checkout, when it can tell.
struct Repos(HashMap<PathBuf, Option<PathBuf>>);

impl Repos {
    fn root(&mut self, dir: &Path) -> Option<PathBuf> {
        self.0
            .entry(dir.to_path_buf())
            .or_insert_with(|| repo_of(dir))
            .clone()
    }

    /// `path` as it is in the main checkout.
    fn main(&mut self, path: &Path) -> PathBuf {
        let Some(dir) = path.parent() else {
            return path.to_path_buf();
        };
        let Some(root) = self.root(dir) else {
            return path.to_path_buf();
        };
        // The worktree's own root: where `.git` is.
        let top = dir.ancestors().find(|a| a.join(".git").exists());
        match top.and_then(|t| path.strip_prefix(t).ok()) {
            Some(rel) => root.join(rel),
            None => path.to_path_buf(),
        }
    }
}

/// The report of `sessions`, with the findings that took at least `worth` tokens.
fn report<'a>(
    sessions: impl IntoIterator<Item = &'a Session>,
    installed: Installed,
    worth: u64,
) -> Report {
    let mut r = Report {
        installed,
        ..Default::default()
    };
    let mut repos = Repos(HashMap::new());
    let mut firsts: BTreeMap<PathBuf, (Vec<u64>, BTreeSet<PathBuf>)> = BTreeMap::new();
    let mut setup: BTreeMap<(Kind, String), Setup> = BTreeMap::new();
    let mut tools: BTreeMap<String, ToolUse> = BTreeMap::new();
    for s in sessions {
        r.sessions += 1;
        r.messages += s.responses;
        r.context += s.context;
        r.subagents.add(&s.subagents);
        let project = repos.root(&s.cwd).unwrap_or_else(|| s.cwd.clone());
        let f = firsts.entry(project.clone()).or_default();
        f.0.push(s.first);
        f.1.insert(s.cwd.clone());
        let plugins: BTreeSet<String> = s
            .loaded
            .keys()
            .filter_map(|(kind, name)| plugin_of(kind, name))
            .collect();
        for p in plugins {
            *r.plugin_sessions.entry(p).or_default() += 1;
        }
        for ((kind, name), bytes) in &s.loaded {
            let name = &match kind {
                Kind::File => repos.main(Path::new(name)).to_string_lossy().into_owned(),
                _ => name.clone(),
            };
            let e = setup
                .entry((kind.clone(), name.clone()))
                .or_insert_with(|| Setup {
                    kind: kind.clone(),
                    name: name.clone(),
                    plugin: plugin_of(kind, name),
                    tokens: 0,
                    sessions: 0,
                    used_in: 0,
                    calls: 0,
                    total: 0,
                    last_used: None,
                    projects: Vec::new(),
                });
            join(&mut e.projects, std::slice::from_ref(&project));
            e.tokens = e.tokens.max(tokens(*bytes));
            e.sessions += 1;
            e.total += tokens(*bytes) * s.responses;
            if let Some(n) = s.used.get(&(kind.clone(), name.clone())) {
                e.used_in += 1;
                e.calls += n;
                e.last_used = e.last_used.max(Some(s.at));
            }
        }
        for (k, u) in &s.tools {
            tools.entry(k.clone()).or_default().add(*u);
        }
        let window = window(&s.model, s.peak);
        r.peaks.push(Peak {
            session: s.id.clone(),
            title: s.title.clone(),
            cwd: s.cwd.clone(),
            model: s.model.clone(),
            peak: s.peak,
            window,
        });
    }
    r.projects = firsts
        .into_iter()
        .map(|(cwd, (v, folders))| Project {
            cwd,
            sessions: v.len() as u64,
            first: median(v),
            folders: folders.into_iter().collect(),
        })
        .collect();
    r.projects.sort_by_key(|a| std::cmp::Reverse(a.first));
    r.past_half = r.peaks.iter().filter(|p| p.share() > 0.5).count() as u64;
    r.peaks.sort_by_key(|a| std::cmp::Reverse(a.peak));
    r.setup = setup.into_values().collect();
    r.setup.sort_by_key(|a| std::cmp::Reverse(a.total));
    r.tools = tools
        .into_iter()
        .map(|(tool, u)| Tool {
            tool,
            calls: u.calls,
            tokens: u.tokens(),
        })
        .collect();
    r.tools.sort_by_key(|a| std::cmp::Reverse(a.tokens));
    r.findings = findings(&r, worth);
    r
}

/// What to fix first: the setup nobody calls, the files that are too long,
/// the noisy tools and the sessions that run too long, largest first.
fn findings(r: &Report, worth: u64) -> Vec<Finding> {
    let mut out = Vec::new();
    // A plugin none of whose skills or servers were called.
    let mut plugins: BTreeMap<&str, (u64, u64, u64, Vec<PathBuf>)> = BTreeMap::new();
    for s in &r.setup {
        if let Some(p) = &s.plugin {
            let e = plugins.entry(p).or_default();
            e.0 += s.total;
            e.1 += s.calls;
            e.2 += s.tokens;
            join(&mut e.3, &s.projects);
        }
    }
    for (plugin, (total, calls, per, projects)) in &plugins {
        if *calls == 0 {
            out.push(Finding {
                title: t!(
                    "usage-finding-plugin-unused",
                    plugin = *plugin,
                    tokens = count(*per)
                )
                .to_string(),
                suggestion: t!("usage-finding-plugin-unused-fix", plugin = *plugin).to_string(),
                place: Place::Plugins,
                tokens: *total,
                fix: Fix::PluginOff {
                    id: r.installed.plugin_id(plugin),
                },
                projects: projects.clone(),
            });
        }
    }
    // Of a plugin that is used, its unused servers can go on their own.
    for s in &r.setup {
        let plugin_unused = s
            .plugin
            .as_deref()
            .is_some_and(|p| plugins.get(p).is_some_and(|e| e.1 == 0));
        if s.kind == Kind::Server && s.unused() && !plugin_unused {
            out.push(Finding {
                title: t!(
                    "usage-finding-server-unused",
                    server = &s.name,
                    tokens = count(s.tokens)
                )
                .to_string(),
                suggestion: t!("usage-finding-server-unused-fix", server = &s.name).to_string(),
                place: Place::Servers,
                tokens: s.total,
                fix: server_fix(r, s),
                projects: s.projects.clone(),
            });
        }
    }
    // Skills outside plugins, and unused ones of used plugins, as one finding.
    let skills: Vec<&Setup> = r
        .setup
        .iter()
        .filter(|s| {
            s.kind == Kind::Skill
                && s.unused()
                && !s
                    .plugin
                    .as_deref()
                    .is_some_and(|p| plugins.get(p).is_some_and(|e| e.1 == 0))
        })
        .collect();
    if !skills.is_empty() {
        let names: Vec<&str> = skills.iter().take(5).map(|s| s.name.as_str()).collect();
        let more = skills.len().saturating_sub(names.len());
        out.push(Finding {
            title: t!(
                "usage-finding-skills-unused",
                count = skills.len(),
                tokens = count(skills.iter().map(|s| s.tokens).sum())
            )
            .to_string(),
            suggestion: if more > 0 {
                t!(
                    "usage-finding-skills-unused-fix-more",
                    names = names.join(", "),
                    count = more
                )
            } else {
                t!("usage-finding-skills-unused-fix", names = names.join(", "))
            }
            .to_string(),
            place: Place::Skills,
            tokens: skills.iter().map(|s| s.total).sum(),
            fix: skills_fix(r, skills.iter().map(|s| s.name.as_str())),
            projects: skills.iter().fold(Vec::new(), |mut all, s| {
                join(&mut all, &s.projects);
                all
            }),
        });
    }
    for s in &r.setup {
        match s.kind {
            Kind::File if s.tokens >= LARGE_FILE => out.push(Finding {
                title: t!(
                    "usage-finding-file-large",
                    file = &s.name,
                    tokens = count(s.tokens)
                )
                .to_string(),
                suggestion: t!("usage-finding-file-large-fix").to_string(),
                place: Place::File(PathBuf::from(&s.name)),
                tokens: s.total,
                fix: Fix::None,
                projects: s.projects.clone(),
            }),
            Kind::Hook => out.push(Finding {
                title: t!("usage-finding-hooks", tokens = count(s.tokens)).to_string(),
                suggestion: t!("usage-finding-hooks-fix").to_string(),
                place: Place::Plugins,
                tokens: s.total,
                fix: Fix::None,
                projects: s.projects.clone(),
            }),
            _ => {}
        }
    }
    let results: u64 = r.tools.iter().map(|t| t.tokens).sum();
    for t in r.tools.iter().take(3) {
        if t.tokens * 5 >= results {
            out.push(Finding {
                title: t!(
                    "usage-finding-tool-noisy",
                    tool = &t.tool,
                    tokens = count(t.tokens),
                    count = t.calls
                )
                .to_string(),
                suggestion: if t.tool.starts_with("bash") {
                    t!("usage-finding-tool-noisy-fix-bash")
                } else {
                    t!("usage-finding-tool-noisy-fix")
                }
                .to_string(),
                place: Place::Nothing,
                tokens: t.tokens,
                fix: Fix::None,
                projects: Vec::new(),
            });
        }
    }
    if r.subagents.opus_messages > 0 && r.subagents.opus_context >= worth {
        let current = r.installed.subagent_model.as_deref().map(str::trim);
        let already_lighter = current.is_some_and(|m| {
            let lower = m.to_ascii_lowercase();
            !lower.is_empty() && lower != "inherit" && !lower.contains("opus")
        });
        let (suggestion, fix) = if already_lighter {
            (
                crate::t!(
                    "usage-where-subagents-opus-already",
                    model = current.unwrap_or_default()
                )
                .to_string(),
                Fix::None,
            )
        } else {
            (
                crate::t!("usage-where-subagents-opus-set").to_string(),
                Fix::SubagentModel {
                    model: "sonnet".into(),
                },
            )
        };
        out.push(Finding {
            title: crate::t!(
                "usage-where-subagents-opus-title",
                count = r.subagents.opus_messages,
                tokens = count(r.subagents.opus_context)
            )
            .to_string(),
            suggestion,
            place: Place::Nothing,
            tokens: r.subagents.opus_context,
            fix,
            projects: Vec::new(),
        });
    }
    if r.sessions > 0 && r.past_half * 5 >= r.sessions && r.past_half > 0 {
        out.push(Finding {
            title: t!(
                "usage-finding-past-half",
                past = r.past_half,
                count = r.sessions
            )
            .to_string(),
            suggestion: t!("usage-finding-past-half-fix").to_string(),
            place: Place::Nothing,
            tokens: r
                .peaks
                .iter()
                .filter(|p| p.share() > 0.5)
                .map(|p| p.peak)
                .sum(),
            fix: Fix::None,
            projects: Vec::new(),
        });
    }
    out.retain(|f| f.tokens >= worth);
    out.sort_by_key(|a| std::cmp::Reverse(a.tokens));
    out
}

/// Turning a server off. One of a plugin names the plugin, which turning it
/// off everywhere turns off.
fn server_fix(r: &Report, s: &Setup) -> Fix {
    Fix::ServerOff {
        name: s.name.clone(),
        plugin: s.plugin.as_deref().map(|p| r.installed.plugin_id(p)),
    }
}

/// Turning off the skills of `names` that have a folder to move: a plugin's
/// and Claude Code's own are left out, and with none left it is `Fix::None`.
fn skills_fix<'a>(r: &Report, names: impl IntoIterator<Item = &'a str>) -> Fix {
    let names: Vec<String> = names
        .into_iter()
        .filter(|n| !n.contains(':') && r.installed.skills.contains(*n))
        .map(str::to_string)
        .collect();
    if names.is_empty() {
        Fix::None
    } else {
        Fix::SkillsOff { names }
    }
}

/// What kind of thing an [`ItemCost`] is.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemKind {
    Skill,
    Server,
    Plugin,
    File,
}

/// What one skill, server, plugin or instructions file cost across the
/// scanned sessions, for the Marketplace to show next to it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ItemCost {
    pub kind: ItemKind,
    /// As the Marketplace names it: the skill (`ship-pr`,
    /// `superpowers:brainstorming`), the server (`doop`,
    /// `plugin:linear:linear`), the plugin's id
    /// (`posthog@claude-plugins-official`, or its short name when the
    /// install is not found) or the file's path.
    pub name: String,
    /// The id of the plugin a skill or server comes with.
    pub plugin: Option<String>,
    /// Tokens it adds to each message (a plugin: its skills and servers together).
    pub tokens_a_message: u64,
    /// Scanned sessions it loaded in.
    pub sessions_loaded: u64,
    /// Unix seconds: when the last session that called it started. `None`
    /// when no scanned session did, and always for a file.
    pub last_used: Option<u64>,
    pub fix: Fix,
    /// The projects ([`Project::cwd`]) whose sessions loaded it.
    pub projects: Vec<PathBuf>,
}

/// What each skill, server, plugin and instructions file of `report` costs,
/// most tokens a message first. Hooks are left out: the transcript does not
/// say whose they are.
pub fn item_costs(report: &Report) -> Vec<ItemCost> {
    let mut out: Vec<ItemCost> = Vec::new();
    let mut plugins: BTreeMap<String, ItemCost> = BTreeMap::new();
    for s in &report.setup {
        let plugin = s.plugin.as_deref().map(|p| report.installed.plugin_id(p));
        let plugin_sessions = s
            .plugin
            .as_ref()
            .and_then(|p| report.plugin_sessions.get(p))
            .copied()
            .unwrap_or(0);
        let (kind, fix) = match s.kind {
            Kind::Skill => (
                ItemKind::Skill,
                skills_fix(report, std::iter::once(s.name.as_str())),
            ),
            Kind::Server => (ItemKind::Server, server_fix(report, s)),
            Kind::File => (ItemKind::File, Fix::None),
            Kind::Hook => continue,
        };
        if let Some(id) = &plugin {
            let p = plugins.entry(id.clone()).or_insert_with(|| ItemCost {
                kind: ItemKind::Plugin,
                name: id.clone(),
                plugin: None,
                tokens_a_message: 0,
                sessions_loaded: plugin_sessions,
                last_used: None,
                fix: Fix::PluginOff { id: id.clone() },
                projects: Vec::new(),
            });
            join(&mut p.projects, &s.projects);
            p.tokens_a_message += s.tokens;
            p.last_used = p.last_used.max(s.last_used);
        }
        out.push(ItemCost {
            kind,
            name: s.name.clone(),
            plugin,
            tokens_a_message: s.tokens,
            sessions_loaded: s.sessions,
            last_used: s.last_used,
            fix,
            projects: s.projects.clone(),
        });
    }
    out.extend(plugins.into_values());
    out.sort_by(|a, b| {
        b.tokens_a_message
            .cmp(&a.tokens_a_message)
            .then_with(|| a.kind.cmp(&b.kind))
            .then_with(|| a.name.cmp(&b.name))
    });
    out
}

/// What one session's setup adds to each of its messages, in tokens.
#[allow(dead_code)] // The Usage and Marketplace views stacked on this call it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct SetupTokens {
    pub skills: u64,
    pub servers: u64,
    /// CLAUDE.md files and what they import.
    pub files: u64,
    /// What hooks added to the session.
    pub hooks: u64,
}

#[allow(dead_code)] // The Usage and Marketplace views stacked on this call it.
impl SetupTokens {
    pub fn total(&self) -> u64 {
        self.skills + self.servers + self.files + self.hooks
    }
}

/// Where one session's tokens went.
#[allow(dead_code)] // The Usage and Marketplace views stacked on this call it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SessionReport {
    pub session: String,
    pub title: String,
    pub cwd: PathBuf,
    pub model: String,
    /// Unix seconds of its first response.
    pub at: u64,
    pub messages: u64,
    /// Context tokens of its first response.
    pub first: u64,
    /// Its setup by kind, in tokens a message.
    pub setup: SetupTokens,
    /// Each piece of its setup, largest total first.
    pub items: Vec<Setup>,
    /// What to fix first, from this session alone.
    pub findings: Vec<Finding>,
    /// The most context tokens one response read.
    pub peak: u64,
    /// The context window `peak` is measured against (an estimate).
    pub window: u64,
    /// The tool results that filled its context, largest first.
    pub tools: Vec<Tool>,
    /// Tokens of all its tool results, listed in `tools` or not.
    pub tools_total: u64,
    /// Context tokens of its responses in order, thinned to a few dozen
    /// points: how it grew.
    pub curve: Vec<u64>,
    /// Token use of subagents spawned by this session.
    pub subagents: Subagents,
}

/// Tool results a session report lists.
#[allow(dead_code)] // The Usage and Marketplace views stacked on this call it.
const SESSION_TOOLS: usize = 10;

#[allow(dead_code)] // The Usage and Marketplace views stacked on this call it.
fn session_of(s: &Session, installed: Installed) -> SessionReport {
    let mut setup = SetupTokens::default();
    for ((kind, _), bytes) in &s.loaded {
        let slot = match kind {
            Kind::Skill => &mut setup.skills,
            Kind::Server => &mut setup.servers,
            Kind::File => &mut setup.files,
            Kind::Hook => &mut setup.hooks,
        };
        *slot += tokens(*bytes);
    }
    let r = report([s], installed, SESSION_WORTH);
    let mut tools = r.tools;
    let tools_total = tools.iter().map(|t| t.tokens).sum();
    tools.truncate(SESSION_TOOLS);
    SessionReport {
        session: s.id.clone(),
        title: s.title.clone(),
        cwd: s.cwd.clone(),
        model: s.model.clone(),
        at: s.at,
        messages: s.responses,
        first: s.first,
        setup,
        items: r.setup,
        findings: r.findings,
        peak: s.peak,
        window: window(&s.model, s.peak),
        tools,
        tools_total,
        curve: s.curve.clone(),
        subagents: s.subagents.clone(),
    }
}

/// The report of the Claude Code session `session_id`, if its transcript is
/// on this computer. Blocking: run it off the main thread. Unchanged
/// transcripts come from the cache [`scan`] fills.
#[allow(dead_code)] // The Usage and Marketplace views stacked on this call it.
pub fn session_report(session_id: &str) -> Option<SessionReport> {
    let s = cached(&root(), |cache| {
        cache
            .values()
            .filter_map(|c| c.session.as_ref())
            .find(|s| s.id == session_id)
            .cloned()
    })?;
    let installed = installed_for([&s]);
    Some(session_of(&s, installed))
}

/// The report of each Claude Code session since `since` (Unix seconds),
/// newest first. Blocking: run it off the main thread.
#[allow(dead_code)] // The Usage and Marketplace views stacked on this call it.
pub fn scan_sessions(since: u64) -> Vec<SessionReport> {
    let all = sessions(&root());
    let mut recent: Vec<&Session> = all.iter().filter(|s| s.at >= since).collect();
    recent.sort_by_key(|s| std::cmp::Reverse(s.at));
    let installed = installed_for(recent.iter().copied());
    recent
        .into_iter()
        .map(|s| session_of(s, installed.clone()))
        .collect()
}

// l10n: the command line, which stays English.
pub const USAGE: &str = "arakun usage where [--days N] [--json]";

// l10n: the command line, which stays English.
const HELP: &str = "\
Where the tokens of Claude Code sessions go, from their transcripts on this
computer: what to fix first, then each project's first-message size, how full
sessions got and which tool results filled them. Setup is what loads with
every message: skills, MCP servers, CLAUDE.md files and hook output. Every
number is an estimate (about 4 bytes a token). Nothing is sent anywhere.
--days N counts the sessions of the last N days (30 by default; 0 for all);
--json prints the whole report as JSON.";

/// `arakun usage where`: reads the transcripts, so it needs no running Arakun.
pub fn cli(args: &[String]) -> i32 {
    let mut days: u64 = 30;
    let mut json = false;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--json" => json = true,
            "--days" => match it.next().and_then(|n| n.parse().ok()) {
                Some(n) => days = n,
                None => {
                    eprintln!("usage: {USAGE}");
                    return 2;
                }
            },
            "-h" | "--help" => {
                println!("usage: {USAGE}\n\n{HELP}");
                return 0;
            }
            _ => {
                eprintln!("usage: {USAGE}");
                return 2;
            }
        }
    }
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let since = if days == 0 {
        0
    } else {
        now.saturating_sub(days * 24 * 3600)
    };
    let r = scan(since);
    if json {
        println!("{}", serde_json::to_string_pretty(&r).unwrap_or_default());
    } else {
        print!("{}", text(&r, days));
    }
    0
}

/// Findings the terminal report lists; `--json` has them all.
const SHOWN: usize = 10;

/// The report for a terminal: findings first, then the numbers behind them.
fn text(r: &Report, days: u64) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    let span = if days == 0 {
        String::new()
    } else {
        // l10n: `arakun usage where` output, which stays English.
        format!(" in the last {days} days")
    };
    if r.sessions == 0 {
        // l10n: `arakun usage where` output, which stays English.
        return format!("No Claude Code sessions{span}.\n");
    }
    let _ = writeln!(
        out,
        // l10n: `arakun usage where` output, which stays English.
        "{} Claude Code sessions{span}, {} messages, ~{} input tokens. All numbers are estimates.\n",
        r.sessions,
        r.messages,
        count(r.context)
    );
    if r.subagents.count > 0 {
        let opus = if r.subagents.opus_messages > 0 {
            // l10n: CLI output stays English.
            format!(" ({} on Opus)", r.subagents.opus_messages)
        } else {
            String::new()
        };
        let _ = writeln!(
            out,
            // l10n: CLI output stays English.
            "Subagents: {} spawned, {} messages, ~{} input tokens{opus}.\n",
            r.subagents.count,
            r.subagents.messages,
            count(r.subagents.context)
        );
    }
    if r.findings.is_empty() {
        // l10n: `arakun usage where` output, which stays English.
        out.push_str("Nothing stands out to fix.\n");
    } else {
        // l10n: `arakun usage where` output, which stays English.
        out.push_str("Fix first\n");
        for (i, f) in r.findings.iter().take(SHOWN).enumerate() {
            let _ = writeln!(
                out,
                // l10n: `arakun usage where` output, which stays English.
                "{:>2}. {}\n    ~{} tokens across these sessions. {}",
                i + 1,
                f.title,
                count(f.tokens),
                f.suggestion
            );
        }
        if r.findings.len() > SHOWN {
            let _ = writeln!(
                out,
                // l10n: `arakun usage where` output, which stays English.
                "    and {} smaller ones (--json lists them all)",
                r.findings.len() - SHOWN
            );
        }
    }
    // l10n: `arakun usage where` output, which stays English.
    out.push_str("\nFirst message, median by project\n");
    for p in r.projects.iter().take(5) {
        let _ = writeln!(
            out,
            "  {:>6}  {} ({} sessions)",
            count(p.first),
            p.cwd.display(),
            p.sessions
        );
    }
    let _ = writeln!(
        out,
        // l10n: `arakun usage where` output, which stays English.
        "\nHow full sessions got: {} of {} passed half their context window",
        r.past_half, r.sessions
    );
    for p in r.peaks.iter().take(3) {
        let name = if p.title.is_empty() {
            &p.session
        } else {
            &p.title
        };
        let _ = writeln!(
            out,
            "  {:>3.0}%  {} of {}  {name}",
            p.share() * 100.,
            count(p.peak),
            count(p.window)
        );
    }
    if !r.tools.is_empty() {
        // l10n: `arakun usage where` output, which stays English.
        out.push_str("\nNoisiest tool results\n");
        for t in r.tools.iter().take(8) {
            let _ = writeln!(
                out,
                "  {:>6}  {} ({} calls)",
                count(t.tokens),
                t.tool,
                t.calls
            );
        }
    }
    out
}

/// A token count for a sentence: `840`, `12k`, `3.4M`.
pub fn count(n: u64) -> String {
    match n {
        0..1_000 => n.to_string(),
        1_000..10_000 => format!("{:.1}k", n as f64 / 1e3).replace(".0k", "k"),
        10_000..1_000_000 => format!("{}k", n / 1_000),
        _ => format!("{:.1}M", n as f64 / 1e6).replace(".0M", "M"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A transcript as Claude Code writes it: setup attachments, a tool list,
    /// two responses that call a skill, a server and Bash, and their results.
    fn fixture() -> String {
        let lines = [
            r#"{"type":"attachment","sessionId":"s1","cwd":"/p","attachment":{"type":"skill_listing","content":"- ship-pr: Ship a pull request.\n- superpowers:brainstorming: Think first.\n- superpowers:tdd: Tests\n  first, then code.\n- loop"}}"#,
            r#"{"type":"attachment","sessionId":"s1","cwd":"/p","attachment":{"type":"mcp_instructions_delta","addedNames":["plugin:linear:linear","doop"],"addedBlocks":["linear:\nUse it for issues.","doop:\nA design canvas."]}}"#,
            r#"{"type":"attachment","sessionId":"s1","cwd":"/p","attachment":{"type":"deferred_tools_delta","addedNames":["mcp__plugin_linear_linear__get_issue","mcp__doop__get_canvas","WebFetch"]}}"#,
            r#"{"type":"attachment","sessionId":"s1","cwd":"/p","attachment":{"type":"instructions","files":[{"path":"/p/CLAUDE.md","type":"Project","content":"Be brief."}]}}"#,
            r#"{"type":"attachment","sessionId":"s1","cwd":"/p","attachment":{"type":"hook_additional_context","content":["You have superpowers."]}}"#,
            r#"{"type":"api-request-shape","sessionId":"s1","shape":{"tools":[{"name":"Bash"},{"name":"mcp__doop__set_frame","description":"Sets a frame."}]}}"#,
            r#"{"type":"ai-title","aiTitle":"Fix the build","sessionId":"s1"}"#,
            r#"{"type":"user","sessionId":"s1","cwd":"/p","message":{"role":"user","content":"<command-name>/ship-pr</command-name>"}}"#,
            r#"{"type":"assistant","timestamp":"2026-11-20T10:00:00Z","sessionId":"s1","requestId":"r1","cwd":"/p","message":{"id":"m1","model":"claude-opus-5-5","content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"cd /p && cargo test"}},{"type":"tool_use","id":"t2","name":"mcp__plugin_linear_linear__get_issue","input":{}}],"usage":{"input_tokens":10,"cache_creation_input_tokens":30000,"cache_read_input_tokens":0,"output_tokens":50}}}"#,
            r#"{"type":"assistant","timestamp":"2026-11-20T10:00:00Z","sessionId":"s1","requestId":"r1","cwd":"/p","message":{"id":"m1","model":"claude-opus-5-5","content":[],"usage":{"input_tokens":10,"cache_creation_input_tokens":30000,"cache_read_input_tokens":0,"output_tokens":50}}}"#,
            r#"{"type":"user","sessionId":"s1","cwd":"/p","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"0123456789abcdef"},{"type":"tool_result","tool_use_id":"t2","content":[{"type":"text","text":"issue"},{"type":"image","source":{}}]}]}}"#,
            r#"{"type":"assistant","timestamp":"2026-11-20T10:01:00Z","sessionId":"s1","requestId":"r2","cwd":"/p","message":{"id":"m2","model":"claude-opus-5-5","content":[{"type":"tool_use","id":"t3","name":"Skill","input":{"skill":"superpowers:brainstorming"}}],"usage":{"input_tokens":5,"cache_creation_input_tokens":100,"cache_read_input_tokens":600000,"output_tokens":20}}}"#,
            r#"{"type":"queue-operation","sessionId":"s1"}"#,
        ];
        lines.join("\n") + "\n"
    }

    fn read_fixture() -> Session {
        // Tests run at once: each read gets its own folder.
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("arakun-where-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("s1.jsonl");
        std::fs::write(&path, fixture()).unwrap();
        let mut s = read_session(&path).unwrap();
        fold_servers(&mut s);
        let _ = std::fs::remove_dir_all(&dir);
        s
    }

    #[test]
    fn a_transcript_says_what_loaded_and_what_was_called() {
        let s = read_fixture();
        assert_eq!(s.id, "s1");
        assert_eq!(s.title, "Fix the build");
        assert_eq!(s.responses, 2, "a repeated response counts once");
        assert_eq!(s.first, 30_010);
        assert_eq!(s.peak, 600_105);
        let loaded: Vec<(Kind, &str)> = s
            .loaded
            .keys()
            .map(|(k, n)| (k.clone(), n.as_str()))
            .collect();
        assert_eq!(
            loaded,
            [
                (Kind::Skill, "loop"),
                (Kind::Skill, "ship-pr"),
                (Kind::Skill, "superpowers:brainstorming"),
                (Kind::Skill, "superpowers:tdd"),
                (Kind::Server, "doop"),
                (Kind::Server, "plugin:linear:linear"),
                (Kind::File, "/p/CLAUDE.md"),
                (Kind::Hook, "hooks"),
            ]
        );
        // A description over two lines counts both.
        assert_eq!(
            s.loaded[&(Kind::Skill, "superpowers:tdd".into())],
            "- superpowers:tdd: Tests\n  first, then code.\n".len() as u64
        );
        // The server's instructions, its deferred tool's name, and the schema
        // of the tool that loads up front.
        let doop = "doop:\nA design canvas.".len()
            + "mcp__doop__get_canvas".len()
            + 2
            + r#"{"description":"Sets a frame.","name":"mcp__doop__set_frame"}"#.len();
        assert_eq!(s.loaded[&(Kind::Server, "doop".into())], doop as u64);
        let used: Vec<&str> = s.used.keys().map(|(_, n)| n.as_str()).collect();
        assert_eq!(
            used,
            [
                "ship-pr",
                "superpowers:brainstorming",
                "plugin:linear:linear"
            ]
        );
        assert_eq!(
            s.tools["bash cargo"],
            ToolUse {
                calls: 1,
                bytes: 16
            }
        );
        assert_eq!(
            s.tools["mcp__plugin_linear_linear__get_issue"],
            ToolUse {
                calls: 1,
                bytes: 6005
            }
        );
    }

    #[test]
    fn the_report_ranks_unused_setup_and_full_sessions() {
        let mut s = read_fixture();
        // Many messages, so the small fixture setup is worth a finding.
        s.responses = 100_000;
        let r = report([&s], Installed::default(), WORTH);
        assert_eq!((r.sessions, r.past_half), (1, 1));
        assert_eq!(r.projects[0].first, 30_010);
        assert_eq!(r.peaks[0].window, 1_000_000);
        let doop = r.setup.iter().find(|x| x.name == "doop").unwrap();
        assert!(doop.unused() && doop.plugin.is_none());
        let linear = r
            .setup
            .iter()
            .find(|x| x.name == "plugin:linear:linear")
            .unwrap();
        assert_eq!(linear.plugin.as_deref(), Some("linear"));
        assert!(!linear.unused());
        let titles: Vec<&str> = r.findings.iter().map(|f| f.title.as_str()).collect();
        assert!(
            titles
                .iter()
                .any(|t| t.starts_with("The doop server was never called")),
            "{titles:?}"
        );
        assert!(
            titles
                .iter()
                .any(|t| t.starts_with("2 skills were never called")),
            "{titles:?}"
        );
        assert!(
            titles.iter().any(|t| t.starts_with("1 of 1 session used")),
            "{titles:?}"
        );
        // superpowers was used through one skill: its plugin stays.
        assert!(
            !titles.iter().any(|t| t.contains("superpowers plugin")),
            "{titles:?}"
        );
        // Ranked largest first.
        assert!(r.findings.windows(2).all(|w| w[0].tokens >= w[1].tokens));
    }

    /// What the fixture's home has installed.
    fn installed() -> Installed {
        Installed {
            plugins: [
                ("linear".to_string(), "linear@official".to_string()),
                ("superpowers".to_string(), "superpowers@dev".to_string()),
                ("posthog".to_string(), "posthog@official".to_string()),
            ]
            .into(),
            skills: ["loop".to_string(), "ship-pr".to_string()].into(),
            subagent_model: None,
        }
    }

    #[test]
    fn each_finding_carries_the_fix_for_it() {
        let mut s = read_fixture();
        s.responses = 100_000;
        let r = report([&s], installed(), WORTH);
        let fix = |start: &str| {
            r.findings
                .iter()
                .find(|f| f.title.starts_with(start))
                .map(|f| f.fix.clone())
                .unwrap_or_else(|| panic!("no {start} in {:?}", r.findings))
        };
        assert_eq!(
            fix("The doop server"),
            Fix::ServerOff {
                name: "doop".into(),
                plugin: None
            }
        );
        // superpowers:tdd comes with a plugin: only loop has a folder to move.
        assert_eq!(
            fix("2 skills were never called"),
            Fix::SkillsOff {
                names: vec!["loop".into()]
            }
        );
        assert_eq!(fix("1 of 1 session used"), Fix::None);
        assert_eq!(fix("Hooks add"), Fix::None);

        let mut p = Session {
            responses: 1_000,
            ..Default::default()
        };
        p.load(Kind::Skill, "posthog:a", 40_000);
        p.load(Kind::Server, "plugin:posthog:posthog", 40_000);
        let r = report([&p], installed(), WORTH);
        assert_eq!(
            r.findings[0].fix,
            Fix::PluginOff {
                id: "posthog@official".into()
            }
        );
        // A plugin nothing knows of keeps its short name.
        let r = report([&p], Installed::default(), WORTH);
        assert_eq!(
            r.findings[0].fix,
            Fix::PluginOff {
                id: "posthog".into()
            }
        );
        let json = serde_json::to_value(&r.findings[0]).unwrap();
        assert_eq!(json["fix"]["action"], "plugin_off");
    }

    #[test]
    fn item_costs_use_the_marketplaces_names() {
        let mut s = read_fixture();
        s.at = 1_700_000_000;
        let r = report([&s], installed(), WORTH);
        let items = item_costs(&r);
        let item = |kind: ItemKind, name: &str| {
            items
                .iter()
                .find(|i| i.kind == kind && i.name == name)
                .unwrap_or_else(|| panic!("no {name} in {items:?}"))
        };
        let server = item(ItemKind::Server, "plugin:linear:linear");
        assert_eq!(server.plugin.as_deref(), Some("linear@official"));
        assert_eq!(server.last_used, Some(1_700_000_000));
        let plugin = item(ItemKind::Plugin, "linear@official");
        assert_eq!(plugin.tokens_a_message, server.tokens_a_message);
        assert_eq!(
            plugin.fix,
            Fix::PluginOff {
                id: "linear@official".into()
            }
        );
        // A plugin's size is its skills' and servers' together.
        let superpowers = item(ItemKind::Plugin, "superpowers@dev");
        assert_eq!(
            superpowers.tokens_a_message,
            item(ItemKind::Skill, "superpowers:brainstorming").tokens_a_message
                + item(ItemKind::Skill, "superpowers:tdd").tokens_a_message
        );
        assert_eq!(item(ItemKind::Skill, "superpowers:tdd").fix, Fix::None);
        assert_eq!(item(ItemKind::Skill, "superpowers:tdd").last_used, None);
        assert_eq!(
            item(ItemKind::Skill, "loop").fix,
            Fix::SkillsOff {
                names: vec!["loop".into()]
            }
        );
        assert_eq!(
            item(ItemKind::Skill, "ship-pr").last_used,
            Some(1_700_000_000)
        );
        assert_eq!(item(ItemKind::File, "/p/CLAUDE.md").fix, Fix::None);
        assert!(items.iter().all(|i| i.name != "hooks"));
        assert!(
            items
                .windows(2)
                .all(|w| w[0].tokens_a_message >= w[1].tokens_a_message)
        );
    }

    #[test]
    fn a_plugin_counts_each_session_any_of_its_parts_loaded_in() {
        let mut a = Session::default();
        a.load(Kind::Skill, "posthog:a", 400);
        let mut b = Session::default();
        b.load(Kind::Server, "plugin:posthog:posthog", 400);
        let r = report([&a, &b], installed(), WORTH);
        let items = item_costs(&r);
        let plugin = items.iter().find(|i| i.kind == ItemKind::Plugin).unwrap();
        assert_eq!(
            (plugin.name.as_str(), plugin.sessions_loaded),
            ("posthog@official", 2)
        );
    }

    #[test]
    fn a_session_report_splits_its_setup_and_finds_its_own_fixes() {
        let mut s = read_fixture();
        s.responses = 10_000;
        let r = session_of(&s, installed());
        assert_eq!(
            (r.session.as_str(), r.title.as_str()),
            ("s1", "Fix the build")
        );
        assert_eq!((r.peak, r.window), (600_105, 1_000_000));
        let by = |k: Kind| {
            s.loaded
                .iter()
                .filter(|((kind, _), _)| *kind == k)
                .map(|(_, b)| tokens(*b))
                .sum::<u64>()
        };
        assert_eq!(r.setup.skills, by(Kind::Skill));
        assert_eq!(r.setup.servers, by(Kind::Server));
        assert_eq!(r.setup.files, tokens("Be brief.".len() as u64));
        assert_eq!(r.setup.hooks, tokens("You have superpowers.".len() as u64));
        assert_eq!(
            r.setup.total(),
            r.setup.skills + r.setup.servers + r.setup.files + r.setup.hooks
        );
        assert_eq!(r.tools[0].tool, "mcp__plugin_linear_linear__get_issue");
        assert!(
            r.findings.iter().any(|f| f.fix
                == Fix::ServerOff {
                    name: "doop".into(),
                    plugin: None
                }),
            "{:?}",
            r.findings
        );
        // Its context per response, in order, ending at the peak.
        assert_eq!(r.curve, vec![30_010, 600_105]);
        assert_eq!(r.tools_total, r.tools.iter().map(|t| t.tokens).sum::<u64>());
    }

    #[test]
    fn a_long_curve_is_thinned_and_keeps_its_peaks() {
        let v: Vec<u64> = (0..200).collect();
        let t = thin(&v, 50);
        assert_eq!(t.len(), 50);
        assert_eq!((t[0], t[49]), (3, 199));
        assert_eq!(thin(&[5, 9], 64), vec![5, 9]);
        let mut spike = vec![1; 100];
        spike[42] = 900;
        assert!(thin(&spike, 10).contains(&900));
    }

    #[test]
    fn a_plugin_nothing_called_is_one_finding() {
        let mut s = Session {
            id: "s".into(),
            model: "claude-opus-5-5".into(),
            responses: 1_000,
            ..Default::default()
        };
        s.load(Kind::Skill, "posthog:a", 40_000);
        s.load(Kind::Skill, "posthog:b", 40_000);
        s.load(Kind::Server, "plugin:posthog:posthog", 40_000);
        let r = report([&s], Installed::default(), WORTH);
        assert_eq!(r.findings.len(), 1, "{:?}", r.findings);
        assert_eq!(r.findings[0].place, Place::Plugins);
        assert!(
            r.findings[0]
                .title
                .starts_with("The posthog plugin was never used")
        );
        assert_eq!(r.findings[0].tokens, 30_000 * 1_000);
    }

    #[test]
    fn a_long_instructions_file_is_worth_splitting() {
        let mut s = Session {
            responses: 100,
            ..Default::default()
        };
        s.load(Kind::File, "/p/AGENTS.md", 40_000);
        s.load(Kind::File, "/p/CLAUDE.md", 40);
        let r = report([&s], Installed::default(), WORTH);
        assert_eq!(r.findings.len(), 1, "{:?}", r.findings);
        assert_eq!(r.findings[0].place, Place::File("/p/AGENTS.md".into()));
    }

    #[test]
    fn a_worktree_counts_as_its_main_checkout() {
        let root = std::env::temp_dir().join(format!("arakun-where-repo-{}", std::process::id()));
        let main = root.join("main");
        let tree = root.join("env/fox");
        std::fs::create_dir_all(main.join(".git/worktrees/fox")).unwrap();
        std::fs::create_dir_all(tree.join("src")).unwrap();
        std::fs::write(
            tree.join(".git"),
            format!("gitdir: {}\n", main.join(".git/worktrees/fox").display()),
        )
        .unwrap();
        assert_eq!(repo_of(&tree.join("src")), Some(main.clone()));
        assert_eq!(repo_of(&main), Some(main.clone()));
        let mut repos = Repos(HashMap::new());
        assert_eq!(repos.main(&tree.join("AGENTS.md")), main.join("AGENTS.md"));
        assert_eq!(
            repos.main(&tree.join("src/CLAUDE.md")),
            main.join("src/CLAUDE.md")
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn findings_and_items_say_their_project_and_its_folders() {
        let root =
            std::env::temp_dir().join(format!("arakun-where-folders-{}", std::process::id()));
        let main = root.join("main");
        let tree = root.join("env/fox");
        std::fs::create_dir_all(main.join(".git/worktrees/fox")).unwrap();
        std::fs::create_dir_all(&tree).unwrap();
        std::fs::write(
            tree.join(".git"),
            format!("gitdir: {}\n", main.join(".git/worktrees/fox").display()),
        )
        .unwrap();
        let session = |cwd: &Path| {
            let mut s = Session {
                cwd: cwd.to_path_buf(),
                responses: 100_000,
                ..Default::default()
            };
            s.load(Kind::Server, "doop", 400);
            s
        };
        let (a, b) = (session(&main), session(&tree));
        let r = report([&a, &b], installed(), WORTH);
        assert_eq!(r.projects.len(), 1);
        assert_eq!(r.projects[0].cwd, main);
        let mut want = vec![main.clone(), tree.clone()];
        want.sort();
        assert_eq!(r.projects[0].folders, want);
        assert_eq!(r.folders_of(&main), want.as_slice());
        assert!(r.folders_of(&tree).is_empty());
        let doop = r
            .findings
            .iter()
            .find(|f| f.title.contains("doop"))
            .unwrap();
        assert_eq!(doop.projects, std::slice::from_ref(&main));
        let items = item_costs(&r);
        assert_eq!(items[0].projects, std::slice::from_ref(&main));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn subagents_are_rolled_up_and_opus_burn_offers_a_fix() {
        let dir =
            std::env::temp_dir().join(format!("arakun-where-subagents-{}", std::process::id()));
        let proj = dir.join("proj");
        let subs = proj.join("s1/subagents");
        std::fs::create_dir_all(&subs).unwrap();
        std::fs::write(proj.join("s1.jsonl"), fixture()).unwrap();
        let sub_opus = [
            r#"{"type":"assistant","timestamp":"2026-11-20T10:02:00Z","sessionId":"s1","requestId":"sr1","message":{"id":"sm1","model":"claude-opus-5-5","usage":{"input_tokens":10,"cache_creation_input_tokens":50000,"cache_read_input_tokens":150000,"output_tokens":40}}}"#,
            r#"{"type":"assistant","timestamp":"2026-11-20T10:02:00Z","sessionId":"s1","requestId":"sr1","message":{"id":"sm1","model":"claude-opus-5-5","usage":{"input_tokens":10,"cache_creation_input_tokens":50000,"cache_read_input_tokens":150000,"output_tokens":40}}}"#,
        ]
        .join("\n")
            + "\n";
        let sub_sonnet = r#"{"type":"assistant","timestamp":"2026-11-20T10:03:00Z","sessionId":"s1","requestId":"sr2","message":{"id":"sm2","model":"claude-sonnet-5-5","usage":{"input_tokens":5,"cache_creation_input_tokens":1000,"cache_read_input_tokens":20000,"output_tokens":30}}}"#;
        std::fs::write(subs.join("agent-a1.jsonl"), sub_opus).unwrap();
        std::fs::write(subs.join("agent-a2.jsonl"), format!("{sub_sonnet}\n")).unwrap();

        let all = sessions(&dir);
        assert_eq!(all.len(), 1);
        assert_eq!(
            all[0].subagents,
            Subagents {
                count: 2,
                messages: 2,
                context: 221_015,
                opus_messages: 1,
                opus_context: 200_010,
            }
        );

        let r = report([&all[0]], Installed::default(), WORTH);
        let finding = r
            .findings
            .iter()
            .find(|f| f.title.contains("ran on Opus"))
            .unwrap();
        assert_eq!(finding.tokens, 200_010);
        assert_eq!(
            finding.fix,
            Fix::SubagentModel {
                model: "sonnet".into(),
            }
        );
        let rendered = text(&r, 7);
        assert!(
            rendered.contains("Subagents: 2 spawned, 2 messages, ~221k input tokens (1 on Opus)."),
            "{rendered}"
        );

        // When CLAUDE_CODE_SUBAGENT_MODEL is already set to a lighter model,
        // the finding stays informational with Fix::None.
        let already = Installed {
            subagent_model: Some("sonnet".into()),
            ..Default::default()
        };
        let r2 = report([&all[0]], already, WORTH);
        let f2 = r2
            .findings
            .iter()
            .find(|f| f.title.contains("ran on Opus"))
            .unwrap();
        assert_eq!(f2.fix, Fix::None);
        assert!(
            f2.suggestion.contains("already set to sonnet"),
            "{}",
            f2.suggestion
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn strip_base64_data_shrinks_huge_image_lines_without_losing_structure() {
        let b64 = "A".repeat(80_000);
        let line = format!(
            r#"{{"type":"user","message":{{"content":[{{"type":"tool_result","tool_use_id":"t1","content":[{{"type":"text","text":"ok"}},{{"type":"image","source":{{"type":"base64","data":"{b64}"}}}}]}}]}}}}"#
        );
        let cleaned = strip_base64_data(&line);
        assert!(cleaned.len() < 512, "len={}", cleaned.len());
        let v: Value = serde_json::from_str(&cleaned).unwrap();
        assert_eq!(result_bytes(&v["message"]["content"][0]["content"]), 6002);
    }

    #[test]
    fn windows_and_names() {
        assert_eq!(window("claude-opus-5-5", 10), 1_000_000);
        assert_eq!(window("claude-haiku-5-5", 10), 200_000);
        assert_eq!(window("claude-3-5-haiku", 300_000), 1_000_000);
        assert_eq!(server_key("plugin:linear:linear"), "plugin_linear_linear");
        assert_eq!(tool_server("mcp__doop__get_canvas"), Some("doop"));
        assert_eq!(plugin_of(&Kind::Server, "doop"), None);
        assert_eq!(count(840), "840");
        assert_eq!(count(1_000), "1k");
        assert_eq!(count(12_345), "12k");
        assert_eq!(count(3_400_000), "3.4M");
    }

    #[test]
    fn json_shape_of_usage_where() {
        let projects = || vec![PathBuf::from("/p")];
        let setup = |(i, kind)| Setup {
            kind,
            name: "doop".into(),
            plugin: (i > 0).then(|| "doop".into()),
            tokens: 1,
            sessions: 1,
            used_in: 1,
            calls: 1,
            total: 1,
            last_used: (i > 0).then_some(1),
            projects: projects(),
        };
        let kinds = [Kind::Skill, Kind::Server, Kind::File, Kind::Hook];
        let places = [
            Place::File("/p/CLAUDE.md".into()),
            Place::Plugins,
            Place::Servers,
            Place::Skills,
            Place::Nothing,
        ];
        let fixes = [
            Fix::PluginOff { id: "doop".into() },
            Fix::ServerOff {
                name: "doop".into(),
                plugin: Some("doop".into()),
            },
            Fix::ServerOff {
                name: "doop".into(),
                plugin: None,
            },
            Fix::SkillsOff {
                names: vec!["loop".into()],
            },
            Fix::SubagentModel {
                model: "haiku".into(),
            },
            Fix::None,
        ];
        let places = places.into_iter().chain([Place::Nothing]);
        let finding = |(place, fix)| Finding {
            title: "The doop server".into(),
            suggestion: "Turn it off".into(),
            place,
            tokens: 1,
            fix,
            projects: projects(),
        };
        let report = Report {
            sessions: 1,
            messages: 1,
            context: 1,
            projects: vec![Project {
                cwd: "/p".into(),
                sessions: 1,
                first: 1,
                folders: projects(),
            }],
            setup: kinds.into_iter().enumerate().map(setup).collect(),
            peaks: vec![Peak {
                session: "s1".into(),
                title: "Fix it".into(),
                cwd: "/p".into(),
                model: "opus".into(),
                peak: 1,
                window: 1,
            }],
            past_half: 1,
            tools: vec![Tool {
                tool: "Bash".into(),
                calls: 1,
                tokens: 1,
            }],
            subagents: Subagents::default(),
            findings: places.zip(fixes).map(finding).collect(),
            installed: Installed::default(),
            plugin_sessions: BTreeMap::new(),
        };
        let report = serde_json::to_value(report).unwrap();
        crate::json_shape::Shape::new("arakun usage where --json", [report])
            .words(&[
                "findings[].fix.action",
                "findings[].place.open",
                "setup[].kind",
            ])
            .check();
    }
}

#[cfg(test)]
mod real {
    /// `cargo test usage_where::real -- --ignored --nocapture`: this machine's report.
    #[test]
    #[ignore]
    fn real_report() {
        let t = std::time::Instant::now();
        let r = super::scan(0);
        println!(
            "{} sessions, {} messages in {:?}",
            r.sessions,
            r.messages,
            t.elapsed()
        );
        for f in &r.findings {
            println!(
                "{:>12}  {}\n              {}",
                f.tokens, f.title, f.suggestion
            );
        }
        for p in r.projects.iter().take(5) {
            println!(
                "first {:>8}  {}  ({} sessions)",
                p.first,
                p.cwd.display(),
                p.sessions
            );
        }
        for t in r.tools.iter().take(8) {
            println!("tool {:>10}  {} ({} calls)", t.tokens, t.tool, t.calls);
        }
    }
}
