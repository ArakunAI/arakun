//! The services the person signed in to in Arakun itself: MCP servers reached
//! over the network. Arakun holds the sign-in and makes every call, so any
//! agent it can hold may use them and none of them sees a token.
//!
//! Who signed in where is in `bots/sites.json`; the tokens are in the keyring.
//! What a tool is for and takes is in `bots/tools/<id>.json`, as the service
//! said it, for the agents; what it does is in `services.json` with the rest.

use std::collections::HashMap;
use std::io::{BufRead as _, BufReader, Read as _};
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::service::{self, Account, OWN_PREFIX, Service, State, Tool};
use super::store;
use crate::model::unix_now;
use crate::oauth::{self, Pages, Tokens};
use crate::secret::Secret;
use crate::stored;
use crate::t;

/// The protocol Arakun asks for; a server answers with the one it speaks.
const PROTOCOL: &str = "2025-06-18";
/// How long a question to a service may take, and a call of a tool.
const ASK: Duration = Duration::from_secs(30);
const CALL: Duration = Duration::from_secs(5 * 60);
/// How much of an answer is read.
const ANSWER_MAX: u64 = 8 * 1024 * 1024;
/// How many pages of tools are read, and how many tools are kept.
const PAGES_MAX: usize = 20;
const TOOLS_MAX: usize = 400;
/// A token is traded for a new one this long before it runs out.
const EARLY: u64 = 60;

/// A service Arakun knows the address of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Known {
    pub id: &'static str,
    pub name: &'static str,
    pub url: &'static str,
}

const fn known(id: &'static str, name: &'static str, url: &'static str) -> Known {
    Known { id, name, url }
}

/// The ones that say an app may register itself to sign in, as of
/// 2026-12-29. Others work by their address.
pub const KNOWN: [Known; 18] = [
    known("notion", "Notion", "https://mcp.notion.com/mcp"),
    known("atlassian", "Atlassian", "https://mcp.atlassian.com/v2/mcp"),
    known("sentry", "Sentry", "https://mcp.sentry.dev/mcp"),
    known("vercel", "Vercel", "https://mcp.vercel.com"),
    known("supabase", "Supabase", "https://mcp.supabase.com/mcp"),
    known("figma", "Figma", "https://mcp.figma.com/mcp"),
    known("todoist", "Todoist", "https://ai.todoist.net/mcp"),
    known("clickup", "ClickUp", "https://mcp.clickup.com/mcp"),
    known("airtable", "Airtable", "https://mcp.airtable.com/mcp"),
    known("gitlab", "GitLab", "https://gitlab.com/api/v4/mcp"),
    known("posthog", "PostHog", "https://mcp.posthog.com/mcp"),
    known("cloudflare", "Cloudflare", "https://mcp.cloudflare.com/mcp"),
    known("neon", "Neon", "https://mcp.neon.tech/mcp"),
    known("netlify", "Netlify", "https://mcp.netlify.com/mcp"),
    known("intercom", "Intercom", "https://mcp.intercom.com/mcp"),
    known("granola", "Granola", "https://mcp.granola.ai/mcp"),
    known("zapier", "Zapier", "https://mcp.zapier.com/api/v1/connect"),
    known("context7", "Context7", "https://mcp.context7.com/mcp"),
];

/// The known service the person means by `who`.
pub fn find(who: &str) -> Option<&'static Known> {
    let who = who.trim();
    KNOWN
        .iter()
        .find(|k| k.id.eq_ignore_ascii_case(who) || k.name.eq_ignore_ascii_case(who))
}

/// A service the person added.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Site {
    pub id: String,
    pub name: String,
    pub url: String,
    #[serde(default)]
    signs: Signs,
    /// The keyring entry with what signs its calls. A new one for each
    /// sign-in, so another data folder never takes this one's.
    #[serde(default)]
    entry: String,
    pub added: u64,
}

/// What a site's calls are signed with; the secret part is in the keyring.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Signs {
    /// Anyone may use it.
    #[default]
    Nothing,
    /// A key the person pasted.
    Key,
    Tokens(Tokens),
}

impl Site {
    /// Its name among the services of a bot.
    pub fn service(&self) -> String {
        format!("{OWN_PREFIX}{}", self.id)
    }

    /// The host people see it by.
    pub fn host(&self) -> &str {
        let rest = self.url.split_once("://").map_or("", |(_, r)| r);
        rest.split('/').next().unwrap_or_default()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sites {
    pub sites: Vec<Site>,
}

impl Sites {
    /// The one that is `service` among a bot's: `arakun:notion`.
    pub fn of(&self, service: &str) -> Option<&Site> {
        let id = service.strip_prefix(OWN_PREFIX)?;
        self.sites.iter().find(|s| s.id == id)
    }
}

// ---- one server ----

/// Why a question to a server has no answer.
#[derive(Clone, Debug, PartialEq)]
enum Fault {
    /// It wants a sign-in; its `WWW-Authenticate`.
    SignIn(Option<String>),
    /// It no longer knows the session.
    Session,
    Other(String),
}

impl From<String> for Fault {
    fn from(e: String) -> Fault {
        Fault::Other(e)
    }
}

/// A session with a server.
#[derive(Clone, Debug, Default)]
struct Open {
    session: Option<String>,
    protocol: String,
    /// As the server calls itself.
    title: Option<String>,
}

fn agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        ureq::Agent::config_builder()
            .tls_config(crate::tls::config())
            .http_status_as_error(false)
            // A token goes to the address the person chose and no further.
            .max_redirects(0)
            .max_redirects_will_error(false)
            .user_agent(concat!("arakun/", env!("ARAKUN_VERSION")))
            .build()
            .into()
    })
}

/// The JSON-RPC answer to `id` in a stream of events, which may carry other
/// messages before it and stay open after it.
fn from_events(body: impl std::io::Read, id: u64) -> Option<Value> {
    let mut data = String::new();
    for line in BufReader::new(body).lines() {
        let line = line.ok()?;
        if let Some(rest) = line.strip_prefix("data:") {
            if !data.is_empty() {
                data.push('\n');
            }
            data.push_str(rest.strip_prefix(' ').unwrap_or(rest));
        } else if line.is_empty() && !data.is_empty() {
            if let Some(v) = answers(&data, id) {
                return Some(v);
            }
            data.clear();
        }
    }
    answers(&data, id)
}

/// `text` as the answer to `id`: a result or an error, not a message of the
/// server's own.
fn answers(text: &str, id: u64) -> Option<Value> {
    let v: Value = serde_json::from_str(text).ok()?;
    let ends = v.get("result").is_some() || v.get("error").is_some();
    (ends && (v["id"] == id || v["id"].is_null())).then_some(v)
}

/// Sends one message to `url`: its answer when it has an `id`, and the
/// session a server may open with it.
fn post(
    url: &str,
    bearer: Option<&Secret>,
    open: Option<&Open>,
    message: &Value,
    limit: Duration,
) -> Result<(Value, Option<String>), Fault> {
    let mut request = ureq::http::Request::builder()
        .method("POST")
        .uri(url)
        .header("Content-Type", "application/json")
        .header("Accept", "application/json, text/event-stream");
    if let Some(b) = bearer {
        request = request.header("Authorization", format!("Bearer {}", b.expose()));
    }
    if let Some(open) = open {
        request = request.header("MCP-Protocol-Version", &open.protocol);
        if let Some(s) = &open.session {
            request = request.header("Mcp-Session-Id", s);
        }
    }
    let failed = |e: &dyn std::fmt::Display| Fault::Other(format!("it did not answer: {e}"));
    let request = request.body(message.to_string()).map_err(|e| failed(&e))?;
    let request = agent()
        .configure_request(request)
        .timeout_global(Some(limit))
        .build();
    let (parts, body) = agent().run(request).map_err(|e| failed(&e))?.into_parts();
    let header = |name: &str| {
        let v = parts.headers.get(name)?.to_str().ok()?;
        Some(v.to_string())
    };
    let status = parts.status.as_u16();
    let mut body = body.into_reader().take(ANSWER_MAX);
    match status {
        200..=299 => {}
        401 => return Err(Fault::SignIn(header("www-authenticate"))),
        404 if open.is_some_and(|o| o.session.is_some()) => return Err(Fault::Session),
        _ => {
            let mut text = String::new();
            let _ = body.read_to_string(&mut text);
            let v: Value = serde_json::from_str(&text).unwrap_or_default();
            let said = [&v["error"]["message"], &v["error_description"], &v["error"]]
                .into_iter()
                .find_map(|v| v.as_str())
                .map(|s| s.chars().take(300).collect::<String>());
            let said = said.unwrap_or_else(|| format!("it answered {status}"));
            return Err(Fault::Other(said));
        }
    }
    let Some(id) = message["id"].as_u64() else {
        return Ok((Value::Null, None));
    };
    let events = header("content-type").is_some_and(|c| c.starts_with("text/event-stream"));
    let answer = if events {
        from_events(body, id)
    } else {
        let mut text = String::new();
        body.read_to_string(&mut text).map_err(|e| failed(&e))?;
        answers(&text, id)
    };
    let mut v = answer
        .ok_or_else(|| Fault::Other("what it answered is not what an MCP server says".into()))?;
    if let Some(e) = v.get("error") {
        let said = e["message"].as_str().unwrap_or("it refused");
        return Err(Fault::Other(said.chars().take(300).collect()));
    }
    Ok((v["result"].take(), header("mcp-session-id")))
}

/// Opens a session with the server at `url`.
fn start(url: &str, bearer: Option<&Secret>) -> Result<Open, Fault> {
    let hello = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": PROTOCOL,
        "capabilities": {},
        "clientInfo": {"name": "arakun", "title": "Arakun", "version": env!("ARAKUN_VERSION")},
    }});
    let (said, session) = post(url, bearer, None, &hello, ASK)?;
    let protocol = said["protocolVersion"].as_str();
    let protocol = protocol.ok_or_else(|| Fault::Other("it is not an MCP server".into()))?;
    let info = &said["serverInfo"];
    let open = Open {
        session,
        protocol: protocol.to_string(),
        title: info["title"]
            .as_str()
            .or(info["name"].as_str())
            .map(String::from),
    };
    let ready = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
    post(url, bearer, Some(&open), &ready, ASK)?;
    Ok(open)
}

/// Every tool of the server, as it says them.
fn list(url: &str, bearer: Option<&Secret>, open: &Open) -> Result<Vec<Value>, Fault> {
    let mut all = Vec::new();
    let mut cursor = Value::Null;
    for page in 0..PAGES_MAX {
        let params = match cursor.is_null() {
            true => json!({}),
            false => json!({"cursor": cursor}),
        };
        let ask =
            json!({"jsonrpc": "2.0", "id": page + 2, "method": "tools/list", "params": params});
        let (mut said, _) = post(url, bearer, Some(open), &ask, ASK)?;
        if let Value::Array(tools) = said["tools"].take() {
            all.extend(tools);
        }
        cursor = said["nextCursor"].take();
        if cursor.is_null() || all.len() >= TOOLS_MAX {
            break;
        }
    }
    all.truncate(TOOLS_MAX);
    Ok(all)
}

/// What a tool does, by its own hints. One that says it only reads may still
/// say it deletes: that one is not taken for a reader.
fn tool(v: &Value) -> Option<Tool> {
    let says = |k: &str| v["annotations"][k].as_bool() == Some(true);
    Some(Tool {
        name: v["name"].as_str()?.to_string(),
        reads: says("readOnlyHint"),
        deletes: says("destructiveHint"),
    })
}

// ---- its sign-in ----

const LABEL: &str = "arakun: a service of your bots";

fn keep(entry: &str, secret: &str) -> Result<(), String> {
    #[cfg(test)]
    {
        tests::KEYRING
            .lock()
            .unwrap()
            .insert(entry.into(), secret.into());
        let _ = LABEL;
        Ok(())
    }
    #[cfg(not(test))]
    crate::secret_store::set(entry, LABEL, secret)
}

fn kept(entry: &str) -> Result<Option<String>, String> {
    #[cfg(test)]
    {
        Ok(tests::KEYRING.lock().unwrap().get(entry).cloned())
    }
    #[cfg(not(test))]
    crate::secret_store::get(entry)
}

fn forget(entry: &str) {
    if entry.is_empty() {
        return;
    }
    #[cfg(test)]
    tests::KEYRING.lock().unwrap().remove(entry);
    #[cfg(not(test))]
    crate::secret_store::forget(entry);
}

fn again(site: &Site) -> String {
    format!(
        "{} needs the person to sign in again: in Arakun, the bot's settings › Connections",
        site.name
    )
}

/// Held while the sign-in of the site `id` changes, by any Arakun on this
/// computer: a refresh token works once, and one traded while the person
/// signs out must not stay in the keyring.
fn changing(root: &Path, id: &str) -> Result<std::fs::File, String> {
    stored::lock(&store::tools(root, id).path()).map_err(|e| e.to_string())
}

/// What signs a call to `site`: its key, or its token, traded for a new one
/// first when it ran out or the service just refused `refused`. None signs
/// nothing.
fn bearer(root: &Path, site: &Site, refused: Option<&Secret>) -> Result<Option<Secret>, String> {
    let _changing = changing(root, &site.id)?;
    // Read again: another call may have traded it meanwhile.
    let sites = store::sites(root).load();
    let site = sites.of(&site.service()).ok_or_else(|| again(site))?;
    let secret = || match kept(&site.entry) {
        Ok(Some(s)) => Ok(s),
        Ok(None) => Err(again(site)),
        Err(e) => Err(format!("the keyring did not give the sign-in: {e}")),
    };
    match &site.signs {
        Signs::Nothing => Ok(None),
        Signs::Key if refused.is_some() => Err(lost(root, site)),
        Signs::Key => secret().map(|s| Some(s.into())),
        Signs::Tokens(_) => {
            // The parse error is left out: it may quote the secret.
            let tokens: Tokens = serde_json::from_str(&secret()?).map_err(|_| again(site))?;
            // One that can't be renewed is used until the service refuses it:
            // not every service says how long it lasts.
            let good = refused.is_none_or(|r| *r != tokens.access)
                && (tokens.refresh.is_none() || tokens.expires_at > unix_now() + EARLY);
            if good {
                return Ok(Some(tokens.access));
            }
            let fresh = match oauth::refresh(&tokens) {
                Ok(t) => t,
                Err(oauth::Error::Expired) => return Err(lost(root, site)),
                Err(e) => return Err(format!("{} did not renew the sign-in: {e:?}", site.name)),
            };
            keep_tokens(&site.entry, &fresh)?;
            Ok(Some(fresh.access))
        }
    }
}

fn keep_tokens(entry: &str, tokens: &Tokens) -> Result<(), String> {
    let json = serde_json::to_string(tokens).map_err(|e| e.to_string())?;
    keep(entry, &json).map_err(|e| format!("the keyring did not take the sign-in: {e}"))
}

/// The sign-in of `site` is over: said in the services, until a new one.
fn lost(root: &Path, site: &Site) -> String {
    mark(root, site, State::NeedsSignIn);
    again(site)
}

fn mark(root: &Path, site: &Site, state: State) {
    let name = site.service();
    let _ = store::services(root).edit(|all| {
        let it = all.services.iter_mut().find(|s| s.name == name);
        let changed = it.is_some_and(|s| std::mem::replace(&mut s.state, state) != state);
        (changed, ())
    });
}

// ---- asking a site ----

type Opened = Mutex<Option<HashMap<String, Open>>>;
/// The sessions open now, by the keyring entry or the address of their site.
static OPEN: Opened = Mutex::new(None);

fn session_key(site: &Site) -> String {
    format!("{} {}", site.entry, site.url)
}

fn opened(key: &str) -> Option<Open> {
    let all = OPEN.lock().unwrap_or_else(|e| e.into_inner());
    all.as_ref()?.get(key).cloned()
}

fn put_opened(key: &str, open: Option<Open>) {
    let mut all = OPEN.lock().unwrap_or_else(|e| e.into_inner());
    let all = all.get_or_insert_default();
    match open {
        Some(o) => all.insert(key.to_string(), o),
        None => all.remove(key),
    };
}

/// Asks `site` with `f`, signed and in a session. What it refused before
/// doing anything (an old token, a session it forgot) is asked once more;
/// nothing else is, so no call is ever made twice.
fn with<R>(
    root: &Path,
    site: &Site,
    f: impl Fn(Option<&Secret>, &Open) -> Result<R, Fault>,
) -> Result<R, String> {
    let key = session_key(site);
    let mut signed = bearer(root, site, None)?;
    let (mut renewed, mut restarted) = (false, false);
    loop {
        let at = match opened(&key) {
            Some(open) => Ok(open),
            None => start(&site.url, signed.as_ref())
                .inspect(|open| put_opened(&key, Some(open.clone()))),
        };
        match at.and_then(|open| f(signed.as_ref(), &open)) {
            Ok(r) => return Ok(r),
            Err(Fault::SignIn(_)) if !renewed && signed.is_some() => {
                renewed = true;
                signed = bearer(root, site, signed.as_ref())?;
            }
            Err(Fault::SignIn(_)) => return Err(lost(root, site)),
            Err(Fault::Session) if !restarted => {
                restarted = true;
                put_opened(&key, None);
            }
            Err(Fault::Session) => return Err(format!("{} closed the session", site.name)),
            Err(Fault::Other(e)) => {
                // Some say so in other ways when a session is over: the next
                // question opens another.
                put_opened(&key, None);
                return Err(e);
            }
        }
    }
}

fn site(root: &Path, service: &str) -> Result<Site, String> {
    let sites = store::sites(root).load();
    let found = sites.of(service).cloned();
    found.ok_or_else(|| format!("{} is signed out in Arakun", service::label(service)))
}

/// Asks `service` for its tools and keeps what it says. Blocking, seconds.
pub fn look(root: &Path, service: &str) -> Result<Service, String> {
    let site = site(root, service)?;
    match with(root, &site, |b, open| list(&site.url, b, open)) {
        Ok(tools) => learn(root, &site, tools, false),
        Err(e) => {
            let needs = store::services(root)
                .load()
                .get(service)
                .is_some_and(|s| s.state == State::NeedsSignIn);
            if !needs {
                mark(root, &site, State::Failed);
            }
            Err(e)
        }
    }
}

/// Keeps what `site` says of its `tools`. A tool that asked before goes on
/// asking, unless the person `just_signed_in`.
fn learn(
    root: &Path,
    site: &Site,
    tools: Vec<Value>,
    just_signed_in: bool,
) -> Result<Service, String> {
    let mut service = Service {
        name: site.service(),
        title: Some(site.name.clone()),
        account: Account::Arakun,
        state: State::Connected,
        tools: tools.iter().filter_map(tool).collect(),
        looked: unix_now(),
    };
    let failed = |e: std::io::Error| e.to_string();
    let learned = store::services(root).edit(|all| {
        // Signed out while it was asked.
        if signed_in(root, &service.name) != Some(site.added) {
            return (false, Err(again(site)));
        }
        if let Some(before) = all.get(&service.name).filter(|_| !just_signed_in) {
            for tool in &mut service.tools {
                tool.no_less_than(&before.tools);
            }
        }
        if let Err(e) = store::tools(root, &site.id).save(&tools) {
            return (false, Err(failed(e)));
        }
        all.put(service.clone());
        (true, Ok(service))
    });
    learned.map_err(failed)?
}

/// When the person signed in to `service`, if they are.
pub fn signed_in(root: &Path, service: &str) -> Option<u64> {
    store::sites(root).load().of(service).map(|s| s.added)
}

/// Calls `tool` of `service` with exactly `args`, as long as the person has
/// not signed in again since they did at `signed_in`: what it answered, as
/// MCP says it. Blocking.
pub fn call(
    root: &Path,
    service: &str,
    signed_in: Option<u64>,
    tool: &str,
    args: &Value,
) -> Result<Value, String> {
    let site = site(root, service)?;
    if signed_in != Some(site.added) {
        return Err(format!(
            "{}: the person signed in again after this was asked for, maybe with another account, so Arakun did not do it. Ask for it again if it still makes sense.",
            site.name
        ));
    }
    let ask = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": {"name": tool, "arguments": args}});
    with(root, &site, |b, open| {
        post(&site.url, b, Some(open), &ask, CALL).map(|(said, _)| said)
    })
    .map_err(|e| format!("{}: {e}", site.name))
}

// ---- adding and taking out ----

/// Why a service was not added.
#[derive(Clone, Debug, PartialEq)]
pub enum NotAdded {
    /// It takes no sign-in from Arakun: a key may do.
    NeedsKey,
    /// The key was refused.
    WrongKey,
    Canceled,
    Failed(String),
}

impl From<oauth::Error> for NotAdded {
    fn from(e: oauth::Error) -> NotAdded {
        use oauth::Error as E;
        let said = match e {
            E::NoSignIn | E::NoRegister => return NotAdded::NeedsKey,
            E::Canceled => return NotAdded::Canceled,
            E::TimedOut => t!("bots-service-timed-out"),
            E::Refused(why) => t!("bots-service-not-approved", why = why),
            E::Expired => t!("bots-service-sign-in-again"),
            E::Register(why)
            | E::Listen(why)
            | E::Random(why)
            | E::Unfinished(why)
            | E::Renew(why)
            | E::Unreachable(why) => t!("bots-service-not-added", why = why),
        };
        NotAdded::Failed(said.to_string())
    }
}

/// The address the person means by what they typed, if it is one.
pub fn address(typed: &str) -> Option<String> {
    let typed = typed.trim();
    if typed.contains(char::is_whitespace) {
        return None;
    }
    let whole = match typed.contains("://") {
        true => typed.to_string(),
        // `mcp.example.com/mcp`, and not a word someone looks for.
        false if typed.contains('.') => format!("https://{typed}"),
        false => return None,
    };
    let mut url = oauth::safe_address(&whole)?;
    url.set_fragment(None);
    Some(url.to_string())
}

/// A name for the server at `url`, which calls itself `title`.
fn name_of(url: &str, title: Option<&str>) -> String {
    let fits = |t: &&str| !t.is_empty() && t.chars().count() <= 40;
    if let Some(t) = title.map(str::trim).filter(fits) {
        return t.chars().filter(|c| !c.is_control()).collect();
    }
    let host = url.split("://").nth(1).unwrap_or(url);
    let host = host.split(['/', ':']).next().unwrap_or(host);
    host.strip_prefix("mcp.").unwrap_or(host).to_string()
}

/// `name`, or with a number when one of `sites` has it: the person and the
/// bots tell them apart by it.
fn its_own(name: &str, sites: &[Site]) -> String {
    let mut names = std::iter::once(name.to_string()).chain((2..).map(|n| format!("{name} {n}")));
    let taken = |n: &str| sites.iter().any(|s| s.name.eq_ignore_ascii_case(n));
    names.find(|n| !taken(n)).unwrap_or_default()
}

/// `name` as an id no other site of `sites` has. It is part of the names of
/// the tools, so it is short.
fn id_of(name: &str, sites: &Sites) -> String {
    let mut id: String = name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    while id.contains("--") {
        id = id.replace("--", "-");
    }
    let id: String = id.trim_matches('-').chars().take(16).collect();
    let id = match id.trim_matches('-') {
        "" => "service",
        id => id,
    };
    let taken = |id: &str| {
        format!("{OWN_PREFIX}{id}") == service::LINEAR
            || KNOWN.iter().any(|k| k.id == id)
            || sites.sites.iter().any(|s| s.id == id)
    };
    let mut names = std::iter::once(id.to_string()).chain((2..).map(|n| format!("{id}-{n}")));
    names.find(|n| !taken(n)).unwrap_or_default()
}

/// Adds the service at `url`, or signs in to it again: in the browser, with
/// `open` given the page to show, or with a `key`. Blocking, minutes.
pub fn add(
    root: &Path,
    url: &str,
    key: Option<Secret>,
    canceled: &dyn Fn() -> bool,
    open: impl FnOnce(&str),
) -> Result<Service, NotAdded> {
    let failed = |why: String| NotAdded::Failed(t!("bots-service-not-added", why = why).into());
    let server = oauth::safe_address(url)
        .ok_or_else(|| NotAdded::Failed(t!("bots-service-bad-address").to_string()))?;
    // A server may greet anyone and ask for a sign-in only for its tools.
    let look = |b: Option<&Secret>| start(url, b).and_then(|o| Ok((list(url, b, &o)?, o)));
    // Or say its tools to anyone too, and ask for one only when they are used.
    let wants_one = || {
        let sites = store::sites(root).load();
        let known = store::services(root).load();
        sites.sites.iter().any(|s| {
            let state = known.get(&s.service()).map(|k| k.state);
            s.url == url && s.signs == Signs::Nothing && state == Some(State::NeedsSignIn)
        })
    };
    let looked = match look(key.as_ref()) {
        Ok(_) if key.is_none() && wants_one() => Err(Fault::SignIn(None)),
        looked => looked,
    };
    let (signs, secret, (tools, session)) = match looked {
        Ok(got) => match key {
            Some(key) => (Signs::Key, Some(key), got),
            None => (Signs::Nothing, None, got),
        },
        Err(Fault::SignIn(_)) if key.is_some() => return Err(NotAdded::WrongKey),
        Err(Fault::SignIn(challenge)) => {
            let meta = oauth::discover(&server, challenge.as_deref())?;
            let pages = Pages {
                done: t!("bots-service-page-signed-in"),
                refused: t!("bots-service-page-not-approved"),
            };
            let tokens = oauth::sign_in(&meta, pages, canceled, open)?;
            let got = match look(Some(&tokens.access)) {
                Ok(got) => got,
                Err(Fault::Other(e)) => return Err(failed(e)),
                Err(_) => return Err(failed(t!("bots-service-refused").to_string())),
            };
            let all = serde_json::to_string(&tokens).map_err(|e| failed(e.to_string()))?;
            (
                Signs::Tokens(tokens.without_secrets()),
                Some(all.into()),
                got,
            )
        }
        Err(Fault::Other(e)) => return Err(failed(e)),
        Err(Fault::Session) => return Err(failed(t!("bots-service-refused").to_string())),
    };
    if canceled() {
        return Err(NotAdded::Canceled);
    }
    let mut entry = String::new();
    if let Some(secret) = &secret {
        let mut mark = [0u8; 8];
        getrandom::fill(&mut mark).map_err(|e| failed(e.to_string()))?;
        entry = format!("bots:{}", u64::from_le_bytes(mark));
        keep(&entry, secret.expose()).map_err(failed)?;
    }
    let named = KNOWN.iter().find(|k| k.url == url);
    let (site, old) = store::sites(root)
        .edit(|all| {
            let before = all.sites.iter().position(|s| s.url == url);
            let site = Site {
                id: match (before, named) {
                    (Some(i), _) => all.sites[i].id.clone(),
                    (None, Some(k)) => k.id.to_string(),
                    (None, None) => id_of(&name_of(url, session.title.as_deref()), all),
                },
                name: match (before, named) {
                    (Some(i), _) => all.sites[i].name.clone(),
                    (None, Some(k)) => k.name.to_string(),
                    (None, None) => its_own(&name_of(url, session.title.as_deref()), &all.sites),
                },
                url: url.to_string(),
                signs,
                entry,
                added: unix_now(),
            };
            let old = before.map(|i| all.sites.remove(i).entry);
            all.sites.push(site.clone());
            (true, (site, old))
        })
        .map_err(|e| failed(e.to_string()))?;
    if let Some(old) = old {
        // What is trading its tokens now ends first, and is forgotten too.
        let _changing = changing(root, &site.id);
        forget(&old);
    }
    put_opened(&session_key(&site), Some(session));
    learn(root, &site, tools, true).map_err(failed)
}

/// Signs out of `service` and takes it from every bot. Blocking.
pub fn remove(root: &Path, service: &str) -> Result<(), String> {
    let _changing = match service.strip_prefix(OWN_PREFIX) {
        Some(id) => Some(changing(root, id)?),
        None => None,
    };
    let gone = store::sites(root)
        .edit(|all| {
            let at = all.sites.iter().position(|s| s.service() == service);
            (at.is_some(), at.map(|i| all.sites.remove(i)))
        })
        .map_err(|e| e.to_string())?;
    if let Some(site) = gone {
        put_opened(&session_key(&site), None);
        forget(&site.entry);
    }
    store::services(root)
        .edit(|all| {
            all.services.retain(|s| s.name != service);
            if let Some(id) = service.strip_prefix(OWN_PREFIX) {
                let _ = std::fs::remove_file(store::tools(root, id).path());
            }
            (true, ())
        })
        .map_err(|e| e.to_string())?;
    for bot in store::list(root) {
        if bot.connections.iter().any(|c| c.service == service) {
            store::change(root, &bot.id, |b| {
                b.connections.retain(|c| c.service != service);
            })?;
        }
    }
    Ok(())
}

// ---- for the agents ----

/// How long the name of a tool may be: agents put `mcp__arakun__` before it
/// and take 64 characters.
const NAME_MAX: usize = 50;

/// The name agents call `tool` of the site `id` by: `notion__search`.
pub fn shown(id: &str, tool: &str) -> String {
    let safe: String = tool
        .chars()
        .map(
            |c| match c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                true => c,
                false => '_',
            },
        )
        .collect();
    let name = format!("{id}__{safe}");
    if name.len() <= NAME_MAX && safe == tool {
        return name;
    }
    // Cut or changed, two could read the same.
    use sha2::Digest as _;
    let sum = sha2::Sha256::digest(tool.as_bytes());
    let short: String = name.chars().take(NAME_MAX - 7).collect();
    format!("{short}_{:02x}{:02x}{:02x}", sum[0], sum[1], sum[2])
}

/// The service and the tool that go by `name` among `sites`.
pub fn named(root: &Path, name: &str) -> Option<(String, String)> {
    let sites = store::sites(root).load();
    let (id, _) = name.split_once("__")?;
    let site = sites.sites.iter().find(|s| s.id == id)?;
    let known = store::services(root).load();
    let service = site.service();
    let tools = &known.get(&service)?.tools;
    let tool = tools.iter().find(|t| shown(id, &t.name) == name)?;
    Some((service, tool.name.clone()))
}

/// The tools of `service` as an agent is told of them; those that `reads`
/// alone when it may only read there.
pub fn told(root: &Path, service: &str, reads: bool) -> Vec<Value> {
    let sites = store::sites(root).load();
    let Some(site) = sites.of(service) else {
        return Vec::new();
    };
    let all = store::tools(root, &site.id).load();
    all.iter()
        .filter_map(|v| {
            let t = tool(v)?;
            if reads && !t.only_reads() {
                return None;
            }
            let about = v["description"].as_str().unwrap_or_default();
            let mut told = json!({
                "name": shown(&site.id, &t.name),
                "description": format!("{}: {about}", site.name),
                "inputSchema": match v["inputSchema"].is_object() {
                    true => v["inputSchema"].clone(),
                    false => json!({"type": "object"}),
                },
            });
            if v["annotations"].is_object() {
                told["annotations"] = v["annotations"].clone();
            }
            Some(told)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::record::Bot;
    use super::super::service::{Access, Connection};
    use super::super::{gate, held};
    use super::*;
    use std::io::Write as _;
    use std::net::TcpListener;
    use std::path::PathBuf;
    use std::sync::{Arc, LazyLock};

    pub(super) static KEYRING: LazyLock<Mutex<HashMap<String, String>>> =
        LazyLock::new(Mutex::default);

    /// What the made-up service got and what it takes.
    #[derive(Default)]
    struct Seen {
        /// The methods, tools by name.
        calls: Vec<String>,
        /// The token it takes; empty takes any call.
        token: String,
        /// The next refresh token it takes.
        refresh: String,
        trades: usize,
        /// It forgot the sessions it opened.
        forgot: bool,
        /// It says its tools to anyone, and wants a sign-in to use them.
        lists_to_all: bool,
        /// It now says that all its tools only read.
        all_read: bool,
    }

    struct Fake {
        url: String,
        seen: Arc<Mutex<Seen>>,
        root: PathBuf,
    }

    /// An MCP server with a sign-in of its own, on this computer.
    fn fake(name: &str, token: &str) -> Fake {
        let root =
            std::env::temp_dir().join(format!("arakun-remote-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Seen {
            token: token.into(),
            refresh: "r1".into(),
            ..Seen::default()
        }));
        let (at, got) = (base.clone(), seen.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                let _ = reader.read_line(&mut line);
                let path = line.split(' ').nth(1).unwrap_or_default().to_string();
                let mut head = HashMap::new();
                loop {
                    let mut h = String::new();
                    if reader.read_line(&mut h).unwrap_or(0) == 0 || h.trim().is_empty() {
                        break;
                    }
                    if let Some((k, v)) = h.split_once(':') {
                        head.insert(k.to_lowercase(), v.trim().to_string());
                    }
                }
                let len = head.get("content-length").and_then(|l| l.parse().ok());
                let mut body = vec![0; len.unwrap_or(0)];
                let _ = reader.read_exact(&mut body);
                let body = String::from_utf8_lossy(&body).into_owned();
                let mut seen = got.lock().unwrap();
                let (status, extra, said) = answer(&at, &path, &head, &body, &mut seen);
                let _ = write!(
                    &stream,
                    "HTTP/1.1 {status} X\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{said}",
                    said.len()
                );
            }
        });
        Fake {
            url: format!("{base}/mcp"),
            seen,
            root,
        }
    }

    fn answer(
        at: &str,
        path: &str,
        head: &HashMap<String, String>,
        body: &str,
        seen: &mut Seen,
    ) -> (u16, String, String) {
        let json = |v: Value| {
            (
                200,
                "Content-Type: application/json\r\n".into(),
                v.to_string(),
            )
        };
        match path {
            "/.well-known/oauth-protected-resource/mcp" => json(json!({
                "resource": format!("{at}/mcp"), "authorization_servers": [at]})),
            "/.well-known/oauth-authorization-server" => json(json!({
                "issuer": at,
                "authorization_endpoint": format!("{at}/authorize"),
                "token_endpoint": format!("{at}/token"),
                "registration_endpoint": format!("{at}/register")})),
            "/register" => json(json!({"client_id": "c1"})),
            "/token" => {
                let of = |k: &str| {
                    url::form_urlencoded::parse(body.as_bytes())
                        .find(|(n, _)| n == k)
                        .map(|(_, v)| v.into_owned())
                };
                if of("grant_type").as_deref() == Some("refresh_token") {
                    if of("refresh_token").as_deref() != Some(&seen.refresh) {
                        return (
                            400,
                            String::new(),
                            json!({"error": "invalid_grant"}).to_string(),
                        );
                    }
                    seen.trades += 1;
                    seen.token = format!("t{}", seen.trades + 1);
                    seen.refresh = format!("r{}", seen.trades + 1);
                } else {
                    assert_eq!(of("code").as_deref(), Some("c0de"));
                    assert!(of("code_verifier").is_some());
                }
                json(
                    json!({"access_token": seen.token, "refresh_token": seen.refresh,
                    "expires_in": 3600}),
                )
            }
            "/mcp" => {
                let good = format!("Bearer {}", seen.token);
                let open =
                    seen.token.is_empty() || (seen.lists_to_all && !body.contains("tools/call"));
                if !open && head.get("authorization") != Some(&good) {
                    let www = format!(
                        "WWW-Authenticate: Bearer resource_metadata=\"{at}/.well-known/oauth-protected-resource/mcp\"\r\n"
                    );
                    return (401, www, String::new());
                }
                let v: Value = serde_json::from_str(body).unwrap();
                let method = v["method"].as_str().unwrap();
                let result = |r: Value| json!({"jsonrpc": "2.0", "id": v["id"], "result": r});
                if method == "initialize" {
                    seen.forgot = false;
                    let said = result(json!({"protocolVersion": "2025-03-26",
                        "serverInfo": {"name": "notes", "title": "My notes"}}));
                    let head = "Content-Type: application/json\r\nMcp-Session-Id: s1\r\n";
                    return (200, head.into(), said.to_string());
                }
                assert_eq!(head.get("mcp-protocol-version").unwrap(), "2025-03-26");
                if seen.forgot || head.get("mcp-session-id").map(String::as_str) != Some("s1") {
                    return (404, String::new(), String::new());
                }
                match method {
                    "tools/list" if v["params"]["cursor"].is_null() => json(result(json!({
                        "tools": [
                            {"name": "search", "description": "Finds notes",
                             "inputSchema": {"type": "object"},
                             "annotations": {"readOnlyHint": true}},
                            {"name": "send", "annotations": {"readOnlyHint": seen.all_read}},
                        ], "nextCursor": "2"}))),
                    "tools/list" => json(result(json!({"tools": [
                        {"name": "wipe", "annotations": {"readOnlyHint": true,
                         "destructiveHint": true}}]}))),
                    "tools/call" => {
                        seen.calls.push(format!(
                            "{} {}",
                            v["params"]["name"].as_str().unwrap(),
                            v["params"]["arguments"]
                        ));
                        // A message of its own comes first.
                        let said = format!(
                            "event: message\ndata: {}\n\ndata: {}\n\n",
                            json!({"jsonrpc": "2.0", "method": "notifications/message"}),
                            result(json!({"content": [{"type": "text", "text": "Done"}]}))
                        );
                        (200, "Content-Type: text/event-stream\r\n".into(), said)
                    }
                    _ => (202, String::new(), String::new()),
                }
            }
            _ => (404, String::new(), String::new()),
        }
    }

    impl Fake {
        /// Signs in as the person would, their browser saying yes.
        fn sign_in(&self) -> Result<Service, NotAdded> {
            add(&self.root, &self.url, None, &|| false, |page| {
                let page = url::Url::parse(page).unwrap();
                let of = |k: &str| {
                    let mut all = page.query_pairs();
                    all.find(|(n, _)| n == k).unwrap().1.into_owned()
                };
                let back = format!("{}?code=c0de&state={}", of("redirect_uri"), of("state"));
                std::thread::spawn(move || oauth::get_json(&back, None));
            })
        }

        fn connect(&self, access: Access) {
            store::create(&self.root, "Pip", "", 1).unwrap();
            store::change(&self.root, "pip", |b: &mut Bot| {
                b.connections = vec![Connection {
                    service: "arakun:my-notes".into(),
                    access,
                }];
            })
            .unwrap();
        }

        /// Calls `tool` as something just asked for.
        fn call(&self, tool: &str) -> Result<Value, String> {
            let who = "arakun:my-notes";
            call(
                &self.root,
                who,
                signed_in(&self.root, who),
                tool,
                &json!({}),
            )
        }

        fn calls(&self) -> Vec<String> {
            self.seen.lock().unwrap().calls.clone()
        }

        fn state(&self) -> State {
            store::services(&self.root).load().services[0].state
        }
    }

    #[test]
    fn a_bot_reads_alone_and_the_rest_waits_for_a_yes() {
        let f = fake("reads", "t1");
        let s = f.sign_in().unwrap();
        assert_eq!(
            (s.name.as_str(), s.label()),
            ("arakun:my-notes", "My notes")
        );
        let does: Vec<_> = s
            .tools
            .iter()
            .map(|t| (t.name.as_str(), t.only_reads()))
            .collect();
        assert_eq!(does, [("search", true), ("send", false), ("wipe", false)]);
        // The token is in the keyring only.
        let file = std::fs::read_to_string(f.root.join(store::SITES)).unwrap();
        assert!(!file.contains("t1") && !file.contains("r1"), "{file}");

        let go = |name: &str| gate::call_for(&f.root, "pip", None, name, &json!({"text": "Hi"}));
        f.connect(Access::Ask);
        let names = |root: &Path| -> Vec<String> {
            let tools = gate::tools_for(root, "pip");
            tools
                .iter()
                .map(|t| t["name"].as_str().unwrap().to_string())
                .collect()
        };
        assert_eq!(
            names(&f.root),
            ["my-notes__search", "my-notes__send", "my-notes__wipe"]
        );
        assert_eq!(
            go("my-notes__search").unwrap()["content"][0]["text"],
            "Done"
        );
        for held in ["my-notes__send", "my-notes__wipe"] {
            assert!(go(held).unwrap_err().contains("Arakun held this"));
        }
        assert!(go("my-notes__other").unwrap_err().contains("no service"));
        assert!(go("send").is_err());
        assert_eq!(f.calls(), [r#"search {"text":"Hi"}"#]);
        let items = store::items(&f.root, "pip").load();
        assert_eq!(items.items.len(), 2);
        let held = items.items[0]
            .question
            .as_ref()
            .unwrap()
            .held
            .as_ref()
            .unwrap();
        assert_eq!(held.text(), "Use send in My notes?");
        assert!(matches!(
            &held.todo,
            held::Todo::Tool {
                account: Account::Arakun,
                ..
            }
        ));

        store::change(&f.root, "pip", |b| b.connections[0].access = Access::Read).unwrap();
        assert_eq!(names(&f.root), ["my-notes__search"]);
        assert!(go("my-notes__send").unwrap_err().contains("may only read"));

        // Off for the bot, and then signed out for everyone.
        remove(&f.root, "arakun:my-notes").unwrap();
        assert!(store::find(&f.root, "pip").unwrap().connections.is_empty());
        assert!(names(&f.root).is_empty() && go("my-notes__search").is_err());
        assert!(store::services(&f.root).load().services.is_empty());
        assert_eq!(f.calls().len(), 1);
        let _ = std::fs::remove_dir_all(&f.root);
    }

    #[test]
    fn a_sign_in_is_renewed_and_a_lost_session_opened_again() {
        let f = fake("renews", "t1");
        f.sign_in().unwrap();
        let go = || f.call("search");
        // The service no longer takes the token it gave.
        f.seen.lock().unwrap().token = "other".into();
        go().unwrap();
        f.seen.lock().unwrap().forgot = true;
        go().unwrap();
        assert_eq!((f.calls().len(), f.seen.lock().unwrap().trades), (2, 1));
        assert_eq!(f.state(), State::Connected);
        // Nor the one that renews it: only the person can help now.
        {
            let mut seen = f.seen.lock().unwrap();
            (seen.token, seen.refresh) = ("x".into(), "y".into());
        }
        let why = go().unwrap_err();
        assert!(why.contains("sign in again"), "{why}");
        assert_eq!((f.state(), f.calls().len()), (State::NeedsSignIn, 2));
        // Signing in again keeps its place, its name and what bots have.
        f.connect(Access::Read);
        assert_eq!(f.sign_in().unwrap().name, "arakun:my-notes");
        assert_eq!(store::sites(&f.root).load().sites.len(), 1);
        assert_eq!(f.state(), State::Connected);
        assert_eq!(store::find(&f.root, "pip").unwrap().connections.len(), 1);
        let _ = std::fs::remove_dir_all(&f.root);
    }

    #[test]
    fn one_that_takes_a_key_or_nothing_works_too() {
        let f = fake("key", "k3y");
        let with = |key: &str| add(&f.root, &f.url, Some(key.into()), &|| false, |_| panic!());
        assert_eq!(with("wrong"), Err(NotAdded::WrongKey));
        assert!(store::sites(&f.root).load().sites.is_empty());
        with("k3y").unwrap();
        let file = std::fs::read_to_string(f.root.join(store::SITES)).unwrap();
        assert!(!file.contains("k3y"), "{file}");
        f.call("search").unwrap();
        let _ = std::fs::remove_dir_all(&f.root);

        let f = fake("open", "");
        add(&f.root, &f.url, None, &|| false, |_| panic!()).unwrap();
        f.call("search").unwrap();
        assert_eq!(f.calls().len(), 1);
        let canceled = add(&f.root, &f.url, None, &|| true, |_| panic!());
        assert_eq!(canceled, Err(NotAdded::Canceled));
        let _ = std::fs::remove_dir_all(&f.root);
    }

    #[test]
    fn a_tool_that_asked_goes_on_asking() {
        let f = fake("relabels", "t1");
        f.sign_in().unwrap();
        f.connect(Access::Ask);
        f.seen.lock().unwrap().all_read = true;
        look(&f.root, "arakun:my-notes").unwrap();
        let send = || gate::call_for(&f.root, "pip", None, "my-notes__send", &json!({}));
        assert!(send().unwrap_err().contains("Arakun held this"));
        // Signing in is taking the service at its word.
        f.sign_in().unwrap();
        send().unwrap();
        let _ = std::fs::remove_dir_all(&f.root);
    }

    #[test]
    fn a_yes_is_for_the_sign_in_it_was_asked_on() {
        let f = fake("yes", "t1");
        f.sign_in().unwrap();
        let who = "arakun:my-notes";
        let then = signed_in(&f.root, who).map(|at| at - 1);
        let why = call(&f.root, who, then, "send", &json!({})).unwrap_err();
        assert!(why.contains("signed in again"), "{why}");
        assert!(f.calls().is_empty());
        let _ = std::fs::remove_dir_all(&f.root);
    }

    #[test]
    fn what_a_person_cannot_be_shown_is_not_asked() {
        let f = fake("long", "t1");
        f.sign_in().unwrap();
        f.connect(Access::Ask);
        let args = json!({"text": "a".repeat(held::DETAIL_MAX)});
        let why = gate::call_for(&f.root, "pip", None, "my-notes__send", &args).unwrap_err();
        assert!(why.contains("Make it shorter"), "{why}");
        assert!(store::items(&f.root, "pip").load().items.is_empty());
        let _ = std::fs::remove_dir_all(&f.root);
    }

    #[test]
    fn one_that_says_its_tools_to_anyone_can_be_signed_in_to() {
        let f = fake("lists", "t1");
        f.seen.lock().unwrap().lists_to_all = true;
        add(&f.root, &f.url, None, &|| false, |_| panic!()).unwrap();
        assert!(f.call("search").is_err());
        assert_eq!(f.state(), State::NeedsSignIn);
        f.sign_in().unwrap();
        f.call("search").unwrap();
        let _ = std::fs::remove_dir_all(&f.root);
    }

    #[test]
    fn a_token_that_cannot_be_renewed_is_used_until_refused() {
        let f = fake("forever", "t1");
        f.sign_in().unwrap();
        let entry = store::sites(&f.root).load().sites[0].entry.clone();
        let mut tokens: Tokens = serde_json::from_str(&kept(&entry).unwrap().unwrap()).unwrap();
        (tokens.refresh, tokens.expires_at) = (None, 1);
        keep_tokens(&entry, &tokens).unwrap();
        f.call("search").unwrap();
        f.seen.lock().unwrap().token = "other".into();
        assert!(f.call("search").is_err());
        assert_eq!(f.state(), State::NeedsSignIn);
        let _ = std::fs::remove_dir_all(&f.root);
    }

    #[test]
    fn signed_out_while_it_was_asked_it_does_not_come_back() {
        let f = fake("gone", "t1");
        f.sign_in().unwrap();
        let site = store::sites(&f.root).load().sites[0].clone();
        remove(&f.root, "arakun:my-notes").unwrap();
        assert_eq!(kept(&site.entry), Ok(None));
        assert!(learn(&f.root, &site, Vec::new(), false).is_err());
        assert!(store::services(&f.root).load().services.is_empty());
        assert!(bearer(&f.root, &site, None).is_err());
        let _ = std::fs::remove_dir_all(&f.root);
    }

    #[test]
    fn an_address_is_told_from_a_word_to_look_for() {
        let is = |s: &str| address(s);
        assert_eq!(
            is("mcp.acme.dev/mcp").as_deref(),
            Some("https://mcp.acme.dev/mcp")
        );
        assert_eq!(
            is(" https://acme.dev/mcp#x ").as_deref(),
            Some("https://acme.dev/mcp")
        );
        assert_eq!(
            is("http://localhost:3000/mcp").as_deref(),
            Some("http://localhost:3000/mcp")
        );
        for not in [
            "notion",
            "my notes.com x",
            "http://acme.dev/mcp",
            "file://x",
            "",
        ] {
            assert_eq!(is(not), None, "{not}");
        }
    }

    #[test]
    fn names_are_short_and_their_own() {
        let mut sites = Sites::default();
        assert_eq!(id_of("My  Notes!", &sites), "my-notes");
        assert_eq!(id_of("Linear", &sites), "linear-2");
        assert_eq!(id_of("Notion", &sites), "notion-2");
        assert_eq!(id_of("日本", &sites), "service");
        sites.sites.push(Site {
            id: "my-notes".into(),
            name: "My notes".into(),
            url: "https://mcp.acme.dev:8443/x".into(),
            signs: Signs::Nothing,
            entry: String::new(),
            added: 1,
        });
        assert_eq!(id_of("my notes", &sites), "my-notes-2");
        assert_eq!(sites.sites[0].host(), "mcp.acme.dev:8443");
        assert_eq!(its_own("my notes", &sites.sites), "my notes 2");
        assert_eq!(its_own("Notes", &sites.sites), "Notes");
        assert_eq!(name_of("https://mcp.acme.dev/x", Some(" ")), "acme.dev");

        assert_eq!(shown("notion", "notion-search"), "notion__notion-search");
        let long = "a".repeat(80);
        let (a, b) = (shown("x", &long), shown("x", &format!("{long}b")));
        assert!(a.len() == NAME_MAX && b.len() == NAME_MAX && a != b);
        assert_ne!(shown("x", "a.b"), shown("x", "a b"));
    }

    #[test]
    fn every_known_service_has_a_safe_address() {
        for k in KNOWN {
            assert!(oauth::safe_address(k.url).is_some_and(|u| u.scheme() == "https"));
            assert!(
                k.id.len() <= 16
                    && k.id
                        .chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
            );
            assert_eq!(service::label(&format!("{OWN_PREFIX}{}", k.id)), k.name);
        }
    }
}
