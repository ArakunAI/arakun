//! Terminals in a server's environments: the shell runs on the server
//! (`server/pty.rs`) and its bytes come over the paired connection; the
//! dock's [`Terminal`] draws them as it does a local one's.
//!
//! The app names each terminal. After a drop it follows them again from
//! the last byte it drew, so a dev server left running there is still
//! there, with what it printed meanwhile.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;

use std::sync::Arc;

use gpui::{App, WeakEntity};

use super::*;
use crate::t;
use crate::terminal::{RemoteOut, RemoteSink, Terminal};

/// The messages about a terminal after its `term_open`.
const TERM_KINDS: [&str; 5] = [
    "term_attach",
    "term_input",
    "term_resize",
    "term_seen",
    "term_close",
];

/// What a terminal sends the server, by server and terminal id.
type Out = (String, String, RemoteOut);

/// The terminals open on servers.
pub(super) struct Terms {
    open: HashMap<String, RemoteTerm>,
    out: mpsc::UnboundedSender<Out>,
    /// Terminals closed while their server was away: it hears once it is back.
    closed_away: Vec<(String, String)>,
    /// Servers too old to say how a command ended (`term_run`).
    can_not_tell: HashSet<String>,
    _out: Task<()>,
}

struct RemoteTerm {
    server: String,
    terminal: WeakEntity<Terminal>,
    /// Opened with `term_run`.
    tells: bool,
}

impl Terms {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Shell>) -> Terms {
        let (out, mut rx) = mpsc::unbounded::<Out>();
        let task = cx.spawn_in(window, async move |this, cx| {
            while let Some(first) = rx.next().await {
                let mut batch = vec![first];
                while let Ok(next) = rx.try_recv() {
                    batch.push(next);
                }
                if this
                    .update(cx, |this, _| this.server_terms_send(batch))
                    .is_err()
                {
                    break;
                }
            }
        });
        Terms {
            open: HashMap::new(),
            out,
            closed_away: Vec::new(),
            can_not_tell: HashSet::new(),
            _out: task,
        }
    }
}

/// Keys typed in a row go out as one message.
fn coalesce(batch: Vec<Out>) -> Vec<Out> {
    let mut merged: Vec<Out> = Vec::with_capacity(batch.len());
    for (server, term, out) in batch {
        if let (Some((s, t, RemoteOut::Input(before))), RemoteOut::Input(more)) =
            (merged.last_mut(), &out)
            && *s == server
            && *t == term
        {
            before.extend_from_slice(more);
            continue;
        }
        merged.push((server, term, out));
    }
    merged
}

fn message(term: &str, out: &RemoteOut) -> Value {
    match out {
        RemoteOut::Input(bytes) => {
            json!({ "type": "term_input", "term": term, "data": B64.encode(bytes) })
        }
        RemoteOut::Resize { cols, rows } => {
            json!({ "type": "term_resize", "term": term, "cols": cols, "rows": rows })
        }
        RemoteOut::Close => json!({ "type": "term_close", "term": term }),
    }
}

/// The message that opens terminal `term` in `place`: with `env`, for a
/// command whose exit code the app waits for.
fn open_message(
    term: &str,
    place: &str,
    run: Option<&str>,
    env: Option<&[(String, String)]>,
    (cols, rows): (usize, usize),
) -> Value {
    match env {
        Some(env) => {
            let env: HashMap<&str, &str> =
                env.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
            json!({
                "type": "term_run", "term": term, "place": place,
                "run": run, "env": env, "cols": cols, "rows": rows,
            })
        }
        None => json!({
            "type": "term_open", "term": term, "place": place,
            "run": run, "cols": cols, "rows": rows,
        }),
    }
}

impl Shell {
    /// A terminal in the server's environment `env_path`, running `run` in
    /// its shell when given. Returns its index in that dock.
    pub(in crate::shell) fn spawn_server_terminal(
        &mut self,
        env_path: &Path,
        run: Option<String>,
        focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<usize> {
        self.open_server_terminal(env_path, run, None, focus, window, cx)
    }

    /// [`Self::spawn_server_terminal`]. With `env`, `run` gets that
    /// environment, and `Terminal::command_code` has its exit code once it
    /// ended.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::shell) fn open_server_terminal(
        &mut self,
        env_path: &Path,
        run: Option<String>,
        env: Option<Vec<(String, String)>>,
        focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<usize> {
        let remote = self.find_env(env_path)?.remote.clone()?;
        if self.connected(&remote.server).is_none() {
            let body = if self.servers_knock(&remote.server, cx) {
                t!("servers-term-waking", machine = &*remote.machine)
            } else {
                t!("servers-term-away", machine = &*remote.machine)
            };
            self.notify(
                crate::island::AlertKind::Warning,
                &t!("servers-term-failed"),
                &body,
                None,
                cx,
            );
            return None;
        }
        let link = self.servers.as_mut()?;
        let term = servers::new_id();
        let sink: RemoteSink = {
            let (out, server, term) = (link.terms.out.clone(), remote.server.clone(), term.clone());
            Arc::new(move |msg| {
                let _ = out.unbounded_send((server.clone(), term.clone(), msg));
            })
        };
        let terminal = Terminal::remote(PathBuf::from(&remote.place), sink, cx);
        link.terms.open.insert(
            term.clone(),
            RemoteTerm {
                server: remote.server.clone(),
                terminal: terminal.downgrade(),
                tells: env.is_some(),
            },
        );
        let size = terminal.read(cx).grid_size();
        if let Some(conn) = link.conns.get(&remote.server) {
            let (run, env) = (run.as_deref(), env.as_deref());
            conn.client
                .send(&open_message(&term, &remote.place, run, env, size));
        }
        self.add_terminal(env_path, terminal, focus, window, cx)
    }

    /// Whether `server` answers now, so a terminal can open there.
    pub(in crate::shell) fn server_connected(&self, server: &str) -> bool {
        self.connected(server).is_some()
    }

    /// Whether the server of environment `env_path` was too old to run a
    /// command and say how it ended, the last time it was asked.
    pub(in crate::shell) fn server_can_not_tell(&self, env_path: &Path) -> bool {
        let remote = self.find_env(env_path).and_then(|e| e.remote.as_ref());
        let old = self.servers.as_ref().map(|link| &link.terms.can_not_tell);
        remote
            .zip(old)
            .is_some_and(|(r, old)| old.contains(&r.server))
    }

    /// Sends what the terminals had to say.
    fn server_terms_send(&mut self, batch: Vec<Out>) {
        let Some(link) = &mut self.servers else {
            return;
        };
        for (server, term, out) in coalesce(batch) {
            let reach = link.conns.get(&server).map(|c| &c.reach);
            if out == RemoteOut::Close {
                link.terms.open.remove(&term);
                if reach != Some(&Reach::Connected) {
                    link.terms.closed_away.push((server, term));
                    continue;
                }
            }
            // Typed while the server is away: lost, as it would be over SSH.
            if reach == Some(&Reach::Connected)
                && let Some(conn) = link.conns.get(&server)
            {
                conn.client.send(&message(&term, &out));
            }
        }
    }

    /// Server `server` is connected again: its terminals pick up where they
    /// were, and those closed meanwhile are hung up.
    pub(super) fn server_terms_back(&mut self, server: &str, cx: &App) {
        let Some(link) = &mut self.servers else {
            return;
        };
        let Some(conn) = link.conns.get(server) else {
            return;
        };
        let terms = &mut link.terms;
        // It may have been updated since.
        terms.can_not_tell.remove(server);
        terms.open.retain(|_, t| t.terminal.upgrade().is_some());
        for (term, t) in terms.open.iter().filter(|(_, t)| t.server == server) {
            let Some(from) = t
                .terminal
                .upgrade()
                .and_then(|e| e.read(cx).remote_offset())
            else {
                continue;
            };
            conn.client
                .send(&json!({ "type": "term_attach", "term": term, "from": from }));
        }
        terms.closed_away.retain(|(s, term)| {
            if s != server {
                return true;
            }
            conn.client
                .send(&json!({ "type": "term_close", "term": term }));
            false
        });
    }

    /// A message about a terminal, or false when `msg` is not one.
    pub(super) fn server_term_message(
        &mut self,
        server: &str,
        msg: &Value,
        cx: &mut Context<Self>,
    ) -> bool {
        let kind = msg["type"].as_str().unwrap_or("");
        let message = text(msg, "message");
        let refused = kind == "error" && older_server_refused(&message, &["term_open"]);
        let can_not_tell = kind == "error" && older_server_refused(&message, &["term_run"]);
        let failed = kind == "error" && msg["about"] == "term_open";
        // What follows an open an older server refused: said once, for the open.
        if kind == "error" && older_server_refused(&message, &TERM_KINDS) {
            return true;
        }
        // The step that waits for the command says why it failed.
        if can_not_tell {
            if let Some(link) = &mut self.servers {
                link.terms.can_not_tell.insert(server.to_string());
            }
            self.end_server_terms(server, true, cx);
            return true;
        }
        if !kind.starts_with("term_") && !refused && !failed {
            return false;
        }
        if refused || failed {
            let body = if refused {
                t!("servers-term-too-old").to_string()
            } else {
                text(msg, "message")
            };
            self.notify(
                crate::island::AlertKind::Failure,
                &t!("servers-term-failed"),
                &body,
                None,
                cx,
            );
            // An older server says no to each one it was asked for.
            if refused {
                self.end_server_terms(server, false, cx);
            }
            return true;
        }
        let term = text(msg, "term");
        match kind {
            "term_output" => {
                let Some(terminal) = self.server_terminal(server, &term) else {
                    return true;
                };
                let (Some(at), Ok(bytes)) = (msg["at"].as_u64(), B64.decode(text(msg, "data")))
                else {
                    return true;
                };
                let drawn = terminal.update(cx, |t, cx| t.feed(at, &bytes, cx));
                self.server_send_raw(
                    server,
                    &json!({ "type": "term_seen", "term": term, "at": drawn }),
                );
            }
            "term_exit" if self.server_terminal(server, &term).is_some() => {
                let code = msg["code"].as_i64().map(|c| c as i32);
                self.server_term_ended(&term, code, cx);
            }
            "term_ran" => {
                let code = msg["code"].as_i64().and_then(|c| i32::try_from(c).ok());
                if let (Some(terminal), Some(code)) = (self.server_terminal(server, &term), code) {
                    terminal.update(cx, |t, _| t.command_exited(code));
                }
            }
            _ => {}
        }
        true
    }

    /// Server `server` refused the terminals it was asked for: all of them,
    /// or with `tells` the ones opened with `term_run`.
    fn end_server_terms(&mut self, server: &str, tells: bool, cx: &mut Context<Self>) {
        let open = self.servers.as_ref().map(|l| &l.terms.open);
        let ended: Vec<String> = open
            .into_iter()
            .flatten()
            .filter(|(_, t)| t.server == server && (t.tells || !tells))
            .map(|(id, _)| id.clone())
            .collect();
        for term in ended {
            self.server_term_ended(&term, None, cx);
        }
    }

    /// A `term_open` the connection dropped before it went: the terminal
    /// never started.
    pub(super) fn server_term_lost(&mut self, msg: &Value, cx: &mut Context<Self>) {
        self.notify(
            crate::island::AlertKind::Warning,
            &t!("servers-term-failed"),
            &t!("servers-term-lost"),
            None,
            cx,
        );
        self.server_term_ended(&text(msg, "term"), None, cx);
    }

    fn server_terminal(&self, server: &str, term: &str) -> Option<Entity<Terminal>> {
        let t = self.servers.as_ref()?.terms.open.get(term)?;
        (t.server == server).then(|| t.terminal.upgrade()).flatten()
    }

    /// The terminal ended there: its tab closes, as a local one's does.
    fn server_term_ended(&mut self, term: &str, code: Option<i32>, cx: &mut Context<Self>) {
        let Some(link) = &mut self.servers else {
            return;
        };
        let Some(t) = link.terms.open.remove(term) else {
            return;
        };
        if let Some(terminal) = t.terminal.upgrade() {
            terminal.update(cx, |t, cx| t.remote_exited(code, cx));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn out(server: &str, term: &str, out: RemoteOut) -> Out {
        (server.into(), term.into(), out)
    }

    #[test]
    fn keys_typed_in_a_row_go_out_together() {
        let batch = vec![
            out("s", "a", RemoteOut::Input(b"l".to_vec())),
            out("s", "a", RemoteOut::Input(b"s".to_vec())),
            out("s", "b", RemoteOut::Input(b"x".to_vec())),
            out("s", "a", RemoteOut::Resize { cols: 90, rows: 30 }),
            out("s", "a", RemoteOut::Input(b"\r".to_vec())),
        ];
        assert_eq!(
            coalesce(batch),
            vec![
                out("s", "a", RemoteOut::Input(b"ls".to_vec())),
                out("s", "b", RemoteOut::Input(b"x".to_vec())),
                out("s", "a", RemoteOut::Resize { cols: 90, rows: 30 }),
                out("s", "a", RemoteOut::Input(b"\r".to_vec())),
            ]
        );
    }

    #[test]
    fn what_a_terminal_says_is_the_server_s_message() {
        let input = message("t1", &RemoteOut::Input(b"hi".to_vec()));
        assert_eq!(input["type"], "term_input");
        assert_eq!(B64.decode(text(&input, "data")).unwrap(), b"hi");
        let close = message("t1", &RemoteOut::Close);
        assert_eq!(close, json!({ "type": "term_close", "term": "t1" }));
    }

    #[test]
    fn a_command_step_takes_its_variables_along() {
        use crate::phone::ClientMsg;
        let env = [("ARAKUN_PR_NUMBER".to_string(), "64".to_string())];
        let open = |env| open_message("t1", "/w/a", Some("make"), env, (80, 24));
        let read = |msg: Value| serde_json::from_value::<ClientMsg>(msg).unwrap();
        let ClientMsg::TermRun { run, env, .. } = read(open(Some(&env))) else {
            panic!("the server would not say how it ended");
        };
        assert_eq!(run, "make");
        assert_eq!(env["ARAKUN_PR_NUMBER"], "64");
        // Any other terminal opens as an older server knows it.
        assert!(matches!(read(open(None)), ClientMsg::TermOpen { .. }));
    }
}
