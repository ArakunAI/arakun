//! A canvas's live socket (`GET /canvases/:id/ws`, `cloud/src/protocol.ts`), kept up from a
//! thread of its own: it dials with the app's session, hands every message to the Canvas
//! tab, and dials again when the connection drops, waiting longer each time. Each dial
//! asks for the ops after the last seq the tab has (`since`), so a drop loses nothing.
//! Messages written while it is down are dropped; the tab sends its edits again once the
//! socket is back.

use std::net::{TcpStream, ToSocketAddrs as _};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, mpsc as std_mpsc};
use std::time::{Duration, Instant};

use futures::channel::mpsc;
use tungstenite::client::IntoClientRequest as _;
use tungstenite::{Message, WebSocket, stream::MaybeTlsStream};

use crate::t;

const RETRY_MIN: Duration = Duration::from_secs(1);
const RETRY_MAX: Duration = Duration::from_secs(30);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// How long a read waits before the loop looks at what there is to send.
const READ_TICK: Duration = Duration::from_millis(10);
const WAIT_TICK: Duration = Duration::from_millis(100);
/// "ping" is answered "pong" without waking the canvas's Durable Object.
const PING: Duration = Duration::from_secs(25);
const SILENCE: Duration = Duration::from_secs(80);
/// How long a connection must hold before a drop is dialed again at once.
const STEADY: Duration = Duration::from_secs(20);
/// The server closes with this when the canvas is deleted.
const CLOSE_DELETED: u16 = 4404;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    Connecting,
    Connected,
    /// Dropped for now; dialing again after the wait.
    Waiting(String),
    /// The server won't have this socket (signed out, no access, deleted).
    Refused(String),
}

pub enum Event {
    Status(Status),
    /// A message from the server, as JSON.
    Message(serde_json::Value),
}

/// The connection. Dropping it hangs up.
pub struct Link {
    out: std_mpsc::Sender<String>,
    stop: Arc<AtomicBool>,
    /// The last seq the tab has: the next dial asks for what came after it.
    seq: Arc<AtomicU64>,
}

pub struct Dial {
    /// The server's origin (`https://canvas.arakun.dev`).
    pub base: String,
    pub canvas: String,
    pub client: String,
    pub session: String,
}

impl Link {
    pub fn open(dial: Dial, seq: u64, events: mpsc::UnboundedSender<Event>) -> Link {
        let (out, queued) = std_mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let seq = Arc::new(AtomicU64::new(seq));
        let runner = Runner {
            dial,
            queued,
            events,
            stop: stop.clone(),
            seq: seq.clone(),
            status: None,
        };
        let _ = std::thread::Builder::new()
            .name("arakun-canvas-socket".into())
            .spawn(move || runner.run());
        Link { out, stop, seq }
    }

    /// A message to the server; dropped while there is no connection.
    pub fn send(&self, text: String) {
        let _ = self.out.send(text);
    }

    pub fn set_seq(&self, seq: u64) {
        self.seq.store(seq, Ordering::Relaxed);
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// The socket's address: `ws(s)://…/canvases/<id>/ws?client=…&since=…`.
pub fn ws_url(base: &str, canvas: &str, client: &str, since: u64) -> String {
    let base = base.trim_end_matches('/');
    let origin = if let Some(rest) = base.strip_prefix("https://") {
        format!("wss://{rest}")
    } else if let Some(rest) = base.strip_prefix("http://") {
        format!("ws://{rest}")
    } else {
        base.to_string()
    };
    let enc = |s: &str| -> String {
        s.bytes()
            .map(|b| {
                if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
                    (b as char).to_string()
                } else {
                    format!("%{b:02X}")
                }
            })
            .collect()
    };
    format!(
        "{origin}/canvases/{}/ws?client={}&since={since}",
        enc(canvas),
        enc(client)
    )
}

enum Ended {
    Retry(String),
    Refused(String),
    Stopped,
}

type Socket = WebSocket<MaybeTlsStream<TcpStream>>;

struct Runner {
    dial: Dial,
    queued: std_mpsc::Receiver<String>,
    events: mpsc::UnboundedSender<Event>,
    stop: Arc<AtomicBool>,
    seq: Arc<AtomicU64>,
    status: Option<Status>,
}

impl Runner {
    fn run(mut self) {
        let mut wait = RETRY_MIN;
        loop {
            if self.stopped() {
                return;
            }
            self.set_status(Status::Connecting);
            let url = ws_url(
                &self.dial.base,
                &self.dial.canvas,
                &self.dial.client,
                self.seq.load(Ordering::Relaxed),
            );
            let ended = match connect(&url, &self.dial.session) {
                Ok(mut ws) => {
                    let since = Instant::now();
                    while self.queued.try_recv().is_ok() {}
                    self.set_status(Status::Connected);
                    let ended = self.talk(&mut ws);
                    if since.elapsed() >= STEADY {
                        wait = RETRY_MIN;
                    }
                    let _ = ws.close(None);
                    let _ = ws.flush();
                    ended
                }
                Err(ended) => ended,
            };
            match ended {
                Ended::Stopped => return,
                Ended::Refused(why) => {
                    self.set_status(Status::Refused(why));
                    return;
                }
                Ended::Retry(why) => {
                    self.set_status(Status::Waiting(why));
                    let until = Instant::now() + wait;
                    while Instant::now() < until {
                        if self.stopped() {
                            return;
                        }
                        while self.queued.try_recv().is_ok() {}
                        std::thread::sleep(WAIT_TICK);
                    }
                    wait = (wait * 2).min(RETRY_MAX);
                }
            }
        }
    }

    fn stopped(&self) -> bool {
        // the tab is gone when nothing reads the events
        self.stop.load(Ordering::Relaxed) || self.events.is_closed()
    }

    fn set_status(&mut self, status: Status) {
        if self.status.as_ref() != Some(&status) {
            self.status = Some(status.clone());
            let _ = self.events.unbounded_send(Event::Status(status));
        }
    }

    fn talk(&mut self, ws: &mut Socket) -> Ended {
        let mut last_heard = Instant::now();
        let mut last_ping = Instant::now();
        loop {
            if self.stopped() {
                return Ended::Stopped;
            }
            // read everything waiting before writing
            loop {
                match ws.read() {
                    Ok(Message::Text(text)) => {
                        last_heard = Instant::now();
                        if text.as_str() == "pong" {
                            continue;
                        }
                        if let Ok(v) = serde_json::from_str(text.as_str()) {
                            let _ = self.events.unbounded_send(Event::Message(v));
                        }
                    }
                    Ok(Message::Close(frame)) => {
                        let _ = ws.flush();
                        return match frame {
                            Some(f) if u16::from(f.code) == CLOSE_DELETED => {
                                Ended::Refused(t!("canvas-live-deleted").to_string())
                            }
                            _ => Ended::Retry(t!("canvas-live-closed").to_string()),
                        };
                    }
                    Ok(_) => last_heard = Instant::now(),
                    Err(e) if would_block(&e) => break,
                    Err(e) => {
                        return Ended::Retry(
                            t!("canvas-live-dropped", error = e.to_string()).to_string(),
                        );
                    }
                }
            }
            for text in self.queued.try_iter() {
                if let Err(e) = ws.send(Message::text(text)) {
                    return Ended::Retry(
                        t!("canvas-live-write-failed", error = e.to_string()).to_string(),
                    );
                }
            }
            if last_heard.elapsed() >= SILENCE {
                return Ended::Retry(t!("canvas-live-quiet").to_string());
            }
            if last_ping.elapsed() >= PING {
                last_ping = Instant::now();
                if let Err(e) = ws.send(Message::text("ping")) {
                    return Ended::Retry(
                        t!("canvas-live-write-failed", error = e.to_string()).to_string(),
                    );
                }
            }
        }
    }
}

fn would_block(e: &tungstenite::Error) -> bool {
    matches!(e, tungstenite::Error::Io(e) if matches!(
        e.kind(),
        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
    ))
}

fn connect(url: &str, session: &str) -> Result<Socket, Ended> {
    let mut request = url.into_client_request().map_err(|e| {
        Ended::Refused(t!("canvas-live-bad-address", error = e.to_string()).to_string())
    })?;
    let value = format!("Bearer {session}")
        .parse()
        .map_err(|_| Ended::Refused(t!("canvas-live-bad-session").to_string()))?;
    request.headers_mut().insert("Authorization", value);
    let host = request.uri().host().unwrap_or_default().to_string();
    let port = request
        .uri()
        .port_u16()
        .unwrap_or(if url.starts_with("wss://") { 443 } else { 80 });
    let stream = dial_tcp(&host, port)?;
    let (ws, _) = tungstenite::client_tls(request, stream).map_err(|e| match e {
        tungstenite::HandshakeError::Failure(tungstenite::Error::Http(res)) => {
            match res.status().as_u16() {
                401 => Ended::Refused(t!("canvas-live-session-refused").to_string()),
                403 => Ended::Refused(t!("canvas-live-forbidden").to_string()),
                404 => Ended::Refused(t!("canvas-live-missing").to_string()),
                status => Ended::Retry(t!("canvas-live-status", status = status).to_string()),
            }
        }
        tungstenite::HandshakeError::Failure(e) => {
            Ended::Retry(t!("canvas-live-connect-failed", error = e.to_string()).to_string())
        }
        tungstenite::HandshakeError::Interrupted(_) => {
            Ended::Retry(t!("canvas-live-handshake").to_string())
        }
    })?;
    match ws.get_ref() {
        MaybeTlsStream::Plain(s) => {
            let _ = s.set_read_timeout(Some(READ_TICK));
        }
        MaybeTlsStream::Rustls(s) => {
            let _ = s.get_ref().set_read_timeout(Some(READ_TICK));
        }
        _ => {}
    }
    Ok(ws)
}

fn dial_tcp(host: &str, port: u16) -> Result<TcpStream, Ended> {
    let mut addrs: Vec<_> = (host, port)
        .to_socket_addrs()
        .map_err(|e| {
            Ended::Retry(
                t!(
                    "canvas-live-resolve-failed",
                    host = host,
                    error = e.to_string()
                )
                .to_string(),
            )
        })?
        .collect();
    // IPv4 first: a broken IPv6 route would otherwise hang each attempt.
    addrs.sort_by_key(|a| !a.is_ipv4());
    let stream = addrs
        .into_iter()
        .find_map(|addr| TcpStream::connect_timeout(&addr, Duration::from_secs(5)).ok())
        .ok_or_else(|| {
            Ended::Retry(t!("canvas-live-unreachable", host = format!("{host}:{port}")).to_string())
        })?;
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(CONNECT_TIMEOUT));
    let _ = stream.set_write_timeout(Some(CONNECT_TIMEOUT));
    Ok(stream)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::client::Client;
    use crate::canvas::model::{self as cm, Edit, Op};
    use serde_json::Value;

    /// What the Canvas tab does with a canvas, without the window: a live copy over the
    /// socket, its own edits shown at once and reconciled, the CLI's edits landing, a
    /// conflict refused and refetched, undo, and sources loaded in batches. Against the
    /// real backend on a canvas it makes and deletes; skipped unless
    /// `ARAKUN_CANVAS_TAB_E2E` is set (`ARAKUN_CANVAS_SESSION_FILE` can hold the session).
    #[test]
    fn end_to_end_with_the_backend() {
        if std::env::var("ARAKUN_CANVAS_TAB_E2E").map_or(true, |v| v.is_empty()) {
            eprintln!("skipped: set ARAKUN_CANVAS_TAB_E2E=1 to run against the backend");
            return;
        }
        let tab = Client::from_env_as("app").unwrap();
        let cli = Client::from_env().unwrap();
        let name = format!("tab-e2e-{}", cm::new_id());
        let state = tab.create_canvas(&name, None).unwrap().value;
        let canvas = state.id.clone();
        let result =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(&tab, &cli, &state)));
        tab.delete_canvas(&canvas).unwrap();
        if let Err(e) = result {
            std::panic::resume_unwind(e);
        }
    }

    struct Tab {
        sync: cm::Sync,
        link: Link,
        rx: mpsc::UnboundedReceiver<Event>,
        hello: bool,
        rejects: Vec<Value>,
    }

    impl Tab {
        /// Handles what the socket said until `done` holds (or fails after 20 s).
        fn until(&mut self, what: &str, done: impl Fn(&Tab) -> bool) {
            let end = Instant::now() + Duration::from_secs(20);
            while !done(self) {
                assert!(Instant::now() < end, "timed out waiting for {what}");
                match self.rx.try_recv() {
                    Ok(Event::Message(m)) => self.on(m),
                    Ok(Event::Status(Status::Refused(why))) => panic!("refused: {why}"),
                    Ok(Event::Status(_)) => {}
                    Err(_) => std::thread::sleep(Duration::from_millis(20)),
                }
            }
        }

        fn on(&mut self, m: Value) {
            match m["t"].as_str().unwrap_or("") {
                "hello" => self.hello = true,
                "ops" => {
                    let ops: Vec<cm::NumberedOp> =
                        serde_json::from_value(m["ops"].clone()).unwrap();
                    let landed = self.sync.land(&ops);
                    assert!(!landed.gap && !landed.reload, "{landed:?}");
                    self.link.set_seq(self.sync.confirmed.seq);
                }
                "ack" => self.sync.acked(m["req"].as_u64().unwrap()),
                "reject" => {
                    let e = m["error"].clone();
                    self.sync.refused(m["req"].as_u64().unwrap());
                    if e["code"] == "conflict" {
                        self.sync.confirmed.set_source(
                            e["frame"].as_str().unwrap(),
                            e["rev"].as_u64().unwrap(),
                            std::sync::Arc::from(e["html"].as_str().unwrap()),
                        );
                    }
                    self.rejects.push(e);
                }
                _ => {}
            }
        }

        fn edit(&mut self, ops: Vec<Op>) -> u64 {
            let view = self.sync.view();
            let req = self.sync.submit(&view, ops).unwrap();
            for msg in self.sync.take_unsent() {
                self.link.send(msg);
            }
            req
        }
    }

    fn run(tab_client: &Client, cli: &Client, state: &crate::canvas::client::CanvasState) {
        let canvas = state.id.clone();
        let (tx, rx) = mpsc::unbounded();
        let link = Link::open(
            Dial {
                base: tab_client.base().into(),
                canvas: canvas.clone(),
                client: tab_client.client_id().into(),
                session: tab_client.session().into(),
            },
            state.seq,
            tx,
        );
        let mut tab = Tab {
            sync: cm::Sync::new(cm::Model::from_state(state), tab_client.client_id().into()),
            link,
            rx,
            hello: false,
            rejects: Vec::new(),
        };
        tab.until("hello", |t| t.hello);

        // an edit of the tab's own: shown before the server answers, then numbered
        let fid = cm::new_id();
        tab.edit(vec![Op::CreateFrame {
            id: Some(fid.clone()),
            page: None,
            name: "Tab".into(),
            x: 0.,
            y: 0.,
            w: 320.,
            h: 200.,
            z: None,
            html: "<body><h1>One</h1></body>".into(),
        }]);
        assert!(tab.sync.view().frames.contains_key(&fid));
        tab.until("the create to come back", |t| {
            t.sync.pending.is_empty() && t.sync.confirmed.frames.contains_key(&fid)
        });

        // the CLI edits the same frame: it lands live
        cli.apply(
            &canvas,
            &[crate::canvas::client::Op::PatchHtml {
                frame: fid.clone(),
                edits: vec![("One".into(), "Two".into())],
            }],
        )
        .unwrap();
        tab.until("the CLI's patch", |t| {
            t.sync.confirmed.frames[&fid].source.as_deref() == Some("<body><h1>Two</h1></body>")
        });

        // a patch made on an old view, after the CLI changed the frame: refused, refetched
        let view = tab.sync.view();
        tab.sync
            .submit(
                &view,
                vec![Op::PatchHtml {
                    frame: fid.clone(),
                    edits: vec![Edit {
                        find: "Two".into(),
                        replace: "Mine".into(),
                    }],
                }],
            )
            .unwrap();
        cli.apply(
            &canvas,
            &[crate::canvas::client::Op::PatchHtml {
                frame: fid.clone(),
                edits: vec![("Two".into(), "Three".into())],
            }],
        )
        .unwrap();
        for msg in tab.sync.take_unsent() {
            tab.link.send(msg);
        }
        tab.until("the conflict", |t| {
            !t.rejects.is_empty() && t.sync.pending.is_empty()
        });
        assert_eq!(tab.rejects[0]["code"], "conflict");
        tab.until("the CLI's second patch", |t| {
            t.sync.confirmed.frames[&fid].source.as_deref() == Some("<body><h1>Three</h1></body>")
        });

        // move, then undo it with the inverse
        let view = tab.sync.view();
        let ops = vec![Op::Move {
            frame: fid.clone(),
            x: 500.,
            y: 40.,
        }];
        let inverse = cm::inverse(&view, &ops).unwrap();
        tab.edit(ops);
        tab.until("the move", |t| {
            t.sync.pending.is_empty() && t.sync.confirmed.frames[&fid].x == 500.
        });
        tab.edit(inverse);
        tab.until("the undo", |t| {
            t.sync.pending.is_empty() && t.sync.confirmed.frames[&fid].x == 0.
        });

        // what the server has is what the tab shows
        let fresh = tab_client.canvas(&canvas).unwrap().value;
        let f = fresh.frames.iter().find(|f| f.id == fid).unwrap();
        assert_eq!((f.x, f.y), (0., 0.));
        assert_eq!(fresh.seq, tab.sync.confirmed.seq);
        let sources = tab_client
            .frame_sources(&canvas, &[fid.clone(), "missing-id".into()])
            .unwrap();
        assert_eq!(sources.len(), 1);
        assert_eq!(sources[0].source, "<body><h1>Three</h1></body>");
        assert_eq!(sources[0].rev, tab.sync.confirmed.frames[&fid].rev);

        // an asset can't be deleted while a frame uses it, and can once nothing does
        let svg = format!(
            "<svg xmlns='http://www.w3.org/2000/svg' width='2' height='2'><title>{}</title></svg>",
            cm::new_id()
        );
        let asset = tab_client
            .upload("e2e.svg", "image/svg+xml", svg.as_bytes())
            .unwrap()
            .value;
        let hash = asset
            .url
            .rsplit('/')
            .next()
            .unwrap()
            .trim_end_matches(".svg");
        tab.edit(vec![Op::SetHtml {
            frame: fid.clone(),
            html: format!("<img src='{}'>", asset.url),
        }]);
        tab.until("the image", |t| t.sync.pending.is_empty());
        let refused = tab_client.delete_asset(hash).unwrap_err();
        assert!(refused.to_string().contains("still used"), "{refused}");
        tab.edit(vec![Op::Delete { frame: fid.clone() }]);
        tab.until("the delete", |t| t.sync.pending.is_empty());
        tab_client.delete_asset(hash).unwrap();
    }

    #[test]
    fn socket_urls() {
        assert_eq!(
            ws_url("https://canvas.arakun.dev/", "c1x9", "app-1f", 32),
            "wss://canvas.arakun.dev/canvases/c1x9/ws?client=app-1f&since=32"
        );
        assert_eq!(
            ws_url("http://localhost:8790", "a b", "c&d", 0),
            "ws://localhost:8790/canvases/a%20b/ws?client=c%26d&since=0"
        );
    }
}
