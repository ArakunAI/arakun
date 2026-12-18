//! Claude's saved sessions as its adapter lists them, with ACP's `session/list`
//! (stable in protocol v1), instead of reading Claude Code's project folder.
//!
//! The adapter answers newest first and sends a `nextCursor` while more remain.
//! It hides archived sessions only from a client that declares JetBrains AIR's
//! `_meta`, so `initialize` declares it. Arakun asks in a short-lived process
//! of its own, because the import dialog has no session to ask through, and
//! falls back to the folder when the adapter is missing, out of date, does not
//! list, or fails.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};
use serde_json::{Value, json};

use super::catalog::AgentSession;
use super::rpc::{Connection, Dialect};
use super::{AgentKind, launch};

/// Pages read before giving up: a cursor that never ends must not hang the dialog.
const MAX_PAGES: usize = 50;

/// How long the whole listing may take. A cold adapter needs a few seconds to start.
const ANSWER: Duration = Duration::from_secs(30);

/// Longest title kept, in characters.
const TITLE: usize = 120;

/// One page of `session/list`.
#[derive(Debug, Default)]
struct Page {
    sessions: Vec<AgentSession>,
    /// Where the next page starts; `None` on the last one.
    next: Option<String>,
}

/// Whether the agent said in `initialize` that it lists sessions
/// (`agentCapabilities.sessionCapabilities.list`).
fn lists_sessions(init: &Value) -> bool {
    let list = &init["agentCapabilities"]["sessionCapabilities"]["list"];
    !list.is_null()
}

/// Whether `title` carries Claude Code's archive prefix, as the adapter's
/// `isArchivedTitle` reads it: `[archived]`, whitespace, then the title.
fn is_archived(title: &str) -> bool {
    title
        .trim_start()
        .strip_prefix("[archived]")
        .is_some_and(|rest| rest.starts_with(char::is_whitespace) && !rest.trim().is_empty())
}

/// The reply to one `session/list` request. A row without an id, a folder or
/// a title (a session with no prompt) is left out, as the folder read does,
/// and so is an archived one the adapter let through.
fn parse_page(result: &Value) -> Page {
    let sessions = result["sessions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| {
            let title = row["title"].as_str()?;
            if is_archived(title) {
                return None;
            }
            let title = title.lines().next()?.trim();
            if title.is_empty() {
                return None;
            }
            Some(AgentSession {
                agent: AgentKind::Claude,
                id: row["sessionId"].as_str()?.to_string(),
                title: title.chars().take(TITLE).collect(),
                cwd: PathBuf::from(row["cwd"].as_str()?),
                updated: row["updatedAt"]
                    .as_str()
                    .and_then(crate::when::parse_iso)
                    .unwrap_or(0),
            })
        })
        .collect();
    let next = result["nextCursor"]
        .as_str()
        .filter(|c| !c.is_empty())
        .map(str::to_string);
    Page { sessions, next }
}

/// Every session `fetch` returns, following `nextCursor` until the last page,
/// each once. `fetch` gets the cursor of the page it must return, `None` for
/// the first.
fn collect_pages(
    mut fetch: impl FnMut(Option<&str>) -> Result<Value>,
) -> Result<Vec<AgentSession>> {
    let mut out = Vec::new();
    let mut ids = HashSet::new();
    let mut cursors = HashSet::new();
    let mut cursor: Option<String> = None;
    for _ in 0..MAX_PAGES {
        let page = parse_page(&fetch(cursor.as_deref())?);
        out.extend(
            page.sessions
                .into_iter()
                .filter(|s| ids.insert(s.id.clone())),
        );
        match page.next {
            // A cursor seen before would loop for ever.
            Some(next) if cursors.insert(next.clone()) => cursor = Some(next),
            _ => return Ok(out),
        }
    }
    Ok(out)
}

/// The sessions Claude's adapter lists for `cwd`, newest first, or `None` when
/// it cannot say: not installed, no `list` capability, or an error. Blocking;
/// run it off the main thread.
pub fn claude_sessions(cwd: &Path) -> Option<Vec<AgentSession>> {
    // `resolve` would repair or update an adapter that is not ready, running
    // npm behind a dialog that only reads; the folder answers instead.
    if !launch::claude_adapter_ready() {
        return None;
    }
    let spec = launch::resolve(AgentKind::Claude, None, false, &|_| {}).ok()?;
    // Dropping the connection stops the adapter.
    let (conn, _incoming) = Connection::spawn(
        AgentKind::Claude,
        &spec,
        &std::env::temp_dir(),
        Dialect::Acp,
    )
    .ok()?;
    list(&conn, cwd)
}

/// The sessions `conn`'s agent lists for `cwd`, newest first; `None` when it
/// does not list them or a request fails.
fn list(conn: &Connection, cwd: &Path) -> Option<Vec<AgentSession>> {
    // A path the protocol's JSON cannot carry is left to the folder read.
    let folder = cwd.to_str()?;
    let deadline = Instant::now() + ANSWER;
    // AIR's `_meta`, without its capabilities: the adapter then hides archived
    // sessions and keeps its plain `offset:N` list.
    let init = ask(
        conn,
        "initialize",
        json!({"protocolVersion": 1, "clientCapabilities": {
            "_meta": {"jetbrains": {"air": {"version": 1}}}
        }}),
        deadline,
    )
    .ok()?;
    if !lists_sessions(&init) {
        return None;
    }
    let mut found =
        collect_pages(|cursor| ask(conn, "session/list", list_params(folder, cursor), deadline))
            .ok()?;
    // Folders that share Claude's project folder name are not this folder.
    found.retain(|s| s.cwd == cwd);
    found.sort_by_key(|s| std::cmp::Reverse(s.updated));
    Some(found)
}

/// The params of one `session/list` request: no `cursor` for the first page.
fn list_params(cwd: &str, cursor: Option<&str>) -> Value {
    let mut params = json!({"cwd": cwd});
    if let Some(cursor) = cursor {
        params["cursor"] = json!(cursor);
    }
    params
}

/// Sends one request and waits for its result until `deadline`.
fn ask(conn: &Connection, method: &str, params: Value, deadline: Instant) -> Result<Value> {
    let reply = conn.request(method, params);
    let (tx, rx) = mpsc::channel();
    // The reply is a future; once the connection drops it ends with an error,
    // so this thread does not outlive a timed-out request.
    std::thread::spawn(move || {
        let _ = tx.send(futures::executor::block_on(reply));
    });
    rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
        .map_err(|_| anyhow!("{method}: no answer"))?
        .map_err(|e| anyhow!("{method}: {}", e.message))
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;

    /// Each request's method and params, as the fake adapter got them.
    type Asked = Arc<Mutex<Vec<(String, Value)>>>;

    /// A fake adapter that answers `initialize` with `init` and each
    /// `session/list` with the next of `pages`; `asked` gets every request's params.
    fn fake_adapter(init: Value, pages: Vec<Result<Value, &'static str>>) -> (Connection, Asked) {
        let asked = Arc::new(Mutex::new(Vec::new()));
        let log = asked.clone();
        let (conn, _events) = Connection::in_process(AgentKind::Claude, move |rx, out| {
            let mut pages = pages.into_iter();
            while let Ok(line) = rx.recv() {
                let msg: Value = serde_json::from_str(&line).unwrap();
                let (id, method) = (msg["id"].clone(), msg["method"].as_str().unwrap_or(""));
                log.lock()
                    .unwrap()
                    .push((method.to_string(), msg["params"].clone()));
                let reply = match method {
                    "initialize" => Ok(init.clone()),
                    "session/list" => pages.next().unwrap_or(Err("no more pages")),
                    _ => Err("unknown method"),
                };
                out(match reply {
                    Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
                    Err(message) => json!({"jsonrpc": "2.0", "id": id,
                                           "error": {"code": -32603, "message": message}}),
                });
            }
        })
        .unwrap();
        (conn, asked)
    }

    fn listing() -> Value {
        json!({"agentCapabilities": {"sessionCapabilities": {"list": {}}}})
    }

    #[test]
    fn the_adapter_is_asked_page_by_page_for_this_folder() {
        let (conn, asked) = fake_adapter(
            listing(),
            vec![
                Ok(json!({"sessions": [
                    row("old", "Old", "2026-12-01T00:00:00Z"),
                    {"sessionId": "other", "cwd": "/p-q", "title": "Other folder",
                     "updatedAt": "2026-12-17T00:00:00Z"},
                ], "nextCursor": "offset:1000"})),
                Ok(json!({"sessions": [row("new", "New", "2026-12-16T00:00:00Z")]})),
            ],
        );
        let found = list(&conn, Path::new("/p")).unwrap();
        let ids: Vec<_> = found.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["new", "old"]);
        let asked = asked.lock().unwrap();
        // Declaring AIR is what makes the adapter hide archived sessions.
        assert_eq!(
            asked[0].1["clientCapabilities"]["_meta"]["jetbrains"]["air"],
            json!({"version": 1})
        );
        let lists: Vec<_> = asked
            .iter()
            .filter(|(m, _)| m == "session/list")
            .map(|(_, p)| p.clone())
            .collect();
        assert_eq!(
            lists,
            [
                json!({"cwd": "/p"}),
                json!({"cwd": "/p", "cursor": "offset:1000"})
            ]
        );
    }

    #[test]
    fn an_adapter_without_the_capability_is_not_asked_to_list() {
        let (conn, asked) = fake_adapter(
            json!({"agentCapabilities": {"loadSession": true}}),
            vec![Ok(
                json!({"sessions": [row("a", "A", "2026-12-17T00:00:00Z")]}),
            )],
        );
        assert!(list(&conn, Path::new("/p")).is_none());
        let methods: Vec<_> = asked
            .lock()
            .unwrap()
            .iter()
            .map(|(m, _)| m.clone())
            .collect();
        assert_eq!(methods, ["initialize"]);
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_that_is_not_utf8_is_left_to_the_folder_read() {
        use std::os::unix::ffi::OsStrExt as _;
        let (conn, asked) = fake_adapter(listing(), vec![]);
        let cwd = Path::new(std::ffi::OsStr::from_bytes(b"/p/\xff"));
        assert!(list(&conn, cwd).is_none());
        assert!(asked.lock().unwrap().is_empty());
    }

    #[test]
    fn a_failed_list_leaves_it_to_the_folder() {
        let (conn, _) = fake_adapter(listing(), vec![Err("Internal error")]);
        assert!(list(&conn, Path::new("/p")).is_none());
    }

    /// Asks the Claude adapter installed on this machine about this checkout,
    /// or the folder in `ARAKUN_LIST_CWD`, and expects the sessions the folder
    /// read finds.
    #[test]
    #[ignore = "starts the Claude adapter installed on this machine"]
    fn the_installed_adapter_lists_what_the_folder_holds() {
        let checkout = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let cwd = std::env::var_os("ARAKUN_LIST_CWD").map_or(checkout.to_path_buf(), PathBuf::from);
        let cwd = cwd.as_path();
        let ids = |found: &[AgentSession]| {
            let mut ids: Vec<_> = found.iter().map(|s| s.id.clone()).collect();
            ids.sort();
            ids
        };
        let listed = claude_sessions(cwd).expect("the adapter lists sessions");
        let read = super::super::catalog::claude_sessions(cwd);
        eprintln!(
            "{} listed, {} read for {}",
            listed.len(),
            read.len(),
            cwd.display()
        );
        assert_eq!(ids(&listed), ids(&read));
    }

    fn row(id: &str, title: &str, at: &str) -> Value {
        json!({"sessionId": id, "cwd": "/p", "title": title, "updatedAt": at})
    }

    #[test]
    fn a_reply_without_a_cursor_is_the_last_page() {
        let page = parse_page(&json!({"sessions": [
            row("a", "Fix the build", "2026-12-17T01:29:00.000Z"),
            row("b", "Add tests", "2026-12-16T00:00:00Z"),
        ]}));
        assert_eq!(page.next, None);
        let ids: Vec<_> = page.sessions.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["a", "b"]);
        assert_eq!(page.sessions[0].agent, AgentKind::Claude);
        assert_eq!(page.sessions[0].title, "Fix the build");
        assert_eq!(page.sessions[0].cwd, Path::new("/p"));
        assert_eq!(
            page.sessions[0].updated,
            crate::when::parse_iso("2026-12-17T01:29:00Z").unwrap()
        );
    }

    #[test]
    fn a_reply_with_a_cursor_names_the_next_page() {
        let page = parse_page(&json!({
            "sessions": [row("a", "One", "2026-12-17T01:29:00Z")],
            "nextCursor": "offset:1000",
        }));
        assert_eq!(page.next.as_deref(), Some("offset:1000"));
        assert_eq!(page.sessions.len(), 1);
        // An empty cursor is the end, not a page to ask for.
        assert_eq!(
            parse_page(&json!({"sessions": [], "nextCursor": ""})).next,
            None
        );
    }

    #[test]
    fn rows_that_cannot_be_opened_are_left_out() {
        let page = parse_page(&json!({"sessions": [
            row("a", "", "2026-12-17T01:29:00Z"),
            {"sessionId": "b", "title": "No folder"},
            {"cwd": "/p", "title": "No id"},
            {"sessionId": "c", "cwd": "/p"},
            row("d", "First line\nsecond line", "not a date"),
        ]}));
        assert_eq!(page.sessions.len(), 1);
        assert_eq!(page.sessions[0].id, "d");
        assert_eq!(page.sessions[0].title, "First line");
        assert_eq!(page.sessions[0].updated, 0);
        let empty = parse_page(&json!({}));
        assert!(empty.sessions.is_empty() && empty.next.is_none());
    }

    #[test]
    fn a_long_title_is_cut() {
        let long = "x".repeat(300);
        let page = parse_page(&json!({"sessions": [row("a", &long, "2026-12-17T01:29:00Z")]}));
        assert_eq!(page.sessions[0].title.chars().count(), TITLE);
    }

    #[test]
    fn the_capability_is_read_from_initialize() {
        let with =
            json!({"agentCapabilities": {"sessionCapabilities": {"list": {}, "resume": {}}}});
        let without = json!({"agentCapabilities": {"sessionCapabilities": {"resume": {}}}});
        let none = json!({"agentCapabilities": {"loadSession": true}});
        assert!(lists_sessions(&with));
        assert!(!lists_sessions(&without));
        assert!(!lists_sessions(&none));
        assert!(!lists_sessions(&json!({})));
    }

    #[test]
    fn pages_are_followed_until_the_cursor_ends() {
        let mut asked = Vec::new();
        let found = collect_pages(|cursor| {
            asked.push(cursor.map(str::to_string));
            Ok(match cursor {
                None => json!({"sessions": [row("a", "A", "2026-12-17T00:00:03Z")], "nextCursor": "offset:1"}),
                Some("offset:1") => json!({"sessions": [row("b", "B", "2026-12-17T00:00:02Z")], "nextCursor": "offset:2"}),
                Some(_) => json!({"sessions": [row("c", "C", "2026-12-17T00:00:01Z")]}),
            })
        })
        .unwrap();
        let ids: Vec<_> = found.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["a", "b", "c"]);
        assert_eq!(
            asked,
            [
                None,
                Some("offset:1".to_string()),
                Some("offset:2".to_string())
            ]
        );
    }

    #[test]
    fn one_page_without_a_cursor_is_asked_once() {
        let mut asks = 0;
        let found = collect_pages(|_| {
            asks += 1;
            Ok(json!({"sessions": [row("a", "A", "2026-12-17T00:00:00Z")]}))
        })
        .unwrap();
        assert_eq!((asks, found.len()), (1, 1));
    }

    #[test]
    fn a_cursor_that_repeats_does_not_loop() {
        let mut asks = 0;
        let found = collect_pages(|_| {
            asks += 1;
            Ok(json!({"sessions": [row("a", "A", "2026-12-17T00:00:00Z")], "nextCursor": "offset:5"}))
        })
        .unwrap();
        // The first page, then the one the cursor named, which names itself again.
        assert_eq!(asks, 2);
        assert_eq!(found.len(), 1);
    }

    #[test]
    fn a_cursor_cycle_ends_and_keeps_each_session_once() {
        let mut asked = Vec::new();
        let found = collect_pages(|cursor| {
            asked.push(cursor.map(str::to_string));
            Ok(match cursor {
                Some("b") => {
                    json!({"sessions": [row("b", "B", "2026-12-17T00:00:01Z")], "nextCursor": "a"})
                }
                _ => {
                    json!({"sessions": [row("a", "A", "2026-12-17T00:00:02Z")], "nextCursor": "b"})
                }
            })
        })
        .unwrap();
        let ids: Vec<_> = found.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["a", "b"]);
        // None → b → a, and a's own `b` is not asked again.
        assert_eq!(asked.len(), 3);
    }

    #[test]
    fn archived_sessions_are_left_out() {
        let page = parse_page(&json!({"sessions": [
            row("a", "[archived] Old work", "2026-12-17T00:00:00Z"),
            row("b", "  [archived]\tTabbed", "2026-12-17T00:00:00Z"),
            row("c", "[archived]Not a prefix", "2026-12-17T00:00:00Z"),
            row("d", "Notes on [archived] logs", "2026-12-17T00:00:00Z"),
        ]}));
        let ids: Vec<_> = page.sessions.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["c", "d"]);
    }

    #[test]
    fn an_error_on_a_later_page_fails_the_whole_list() {
        let result = collect_pages(|cursor| match cursor {
            None => Ok(json!({"sessions": [], "nextCursor": "offset:1"})),
            Some(_) => Err(anyhow!("session/list: no answer")),
        });
        assert!(result.is_err());
    }
}
