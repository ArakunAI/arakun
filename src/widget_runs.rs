//! Installed community widgets, running. Each widget gets a thread of its
//! own (a `crate::widget::sandbox::Widget` is not `Send`), with the real host
//! from `crate::widget::local` behind it and a `Runner` that keeps its time.
//!
//! A widget only refreshes while it is on screen: the shell says which ones
//! are, and the others wait on their channel without waking. What a thread
//! draws comes back as an [`Event`], and the shell redraws only when that
//! changed, so nothing redraws while the app is idle.
//!
//! The shell passes in what the host can't read by itself: the sessions of
//! the widget's project (titles and states, never messages). Notices go back
//! as events, shown with the widget's name. Tokens come from the keyring.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant, SystemTime};

use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};

use crate::t;
use crate::widget::blocks::Block;
use crate::widget::local::Local;
use crate::widget::sandbox::{SessionInfo, Widget};
use crate::widget::state::{Runner, Status};
use crate::widget::store::{self, Place, Record, Store};

/// How often a widget loaded from a folder looks at its files while it
/// shows, so its author sees an edit without reloading by hand. Only the
/// thread wakes; the window redraws when the files changed.
const FOLDER_POLL: Duration = Duration::from_secs(2);

/// What a session's state is called in `sessions()`: words of the widget
/// API, which scripts compare, so never translated.
pub mod state {
    pub const WORKING: &str = "working";
    pub const NEEDS_YOU: &str = "needs you"; // l10n: a value of the widget API
    pub const DONE: &str = "done";
    pub const ERROR: &str = "error";
}

/// A message to a widget's thread. Dropping its sender stops it.
enum Cmd {
    /// Whether it is on screen: it refreshes only while it is.
    Shown(bool),
    /// Refresh from the ⋯ menu.
    Refresh,
    /// The sessions of its project, for `sessions()`.
    Sessions(Vec<SessionInfo>),
}

/// What a widget's thread sends back.
pub enum Event {
    Drawn {
        id: String,
        run: u64,
        live: Live,
    },
    Notice {
        id: String,
        run: u64,
        title: String,
        text: String,
    },
    /// The files in the folder of a widget loaded from one changed.
    FolderChanged {
        id: String,
    },
}

/// What a widget shows now.
#[derive(Clone, Debug, PartialEq)]
pub struct Live {
    pub status: Status,
    pub block: Option<Block>,
    pub last_ok: Option<SystemTime>,
}

impl Default for Live {
    fn default() -> Live {
        Live {
            status: Status::Starting,
            block: None,
            last_ok: None,
        }
    }
}

/// What a running thread was started with: a change starts it again.
#[derive(Clone, PartialEq)]
struct Key {
    version: String,
    hash: String,
    size: String,
    project: PathBuf,
}

impl Key {
    fn of(rec: &Record) -> Key {
        Key {
            version: rec.version.clone(),
            hash: rec.source.hash.clone(),
            size: rec.size.clone(),
            project: rec.project.clone(),
        }
    }
}

struct Run {
    key: Key,
    /// Which start this is, so a thread that was replaced can't overwrite
    /// what its successor drew.
    run: u64,
    tx: mpsc::Sender<Cmd>,
    shown: bool,
    sessions: Vec<SessionInfo>,
    live: Live,
}

/// The installed widgets and the threads of the ones that run.
pub struct Runs {
    dir: PathBuf,
    /// As `widgets.toml` has them.
    pub records: Vec<Record>,
    /// Why `widgets.toml` could not be read.
    pub error: Option<String>,
    /// Why loading a widget from its folder again failed, by id. Shown on the
    /// widget until a load works.
    pub reload_errors: HashMap<String, String>,
    runs: HashMap<String, Run>,
    events: UnboundedSender<Event>,
    starts: u64,
}

impl Runs {
    /// The widgets in `dir`, none running yet; the receiver gets what their
    /// threads send.
    pub fn new(dir: PathBuf) -> (Runs, UnboundedReceiver<Event>) {
        let (events, rx) = unbounded();
        let runs = Runs {
            dir,
            records: Vec::new(),
            error: None,
            reload_errors: HashMap::new(),
            runs: HashMap::new(),
            events,
            starts: 0,
        };
        (runs, rx)
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Reads `widgets.toml` again and starts, restarts or stops threads to
    /// match it.
    pub fn reload(&mut self) {
        match Store::open(&self.dir) {
            Ok(s) => {
                self.records = s.widgets;
                self.error = None;
            }
            Err(e) => self.error = Some(e),
        }
        let wanted: HashMap<String, Key> = self
            .records
            .iter()
            .filter(|r| r.runs())
            .map(|r| (r.id.clone(), Key::of(r)))
            .collect();
        self.runs
            .retain(|id, run| wanted.get(id).is_some_and(|k| *k == run.key));
        let starting: Vec<Record> = self
            .records
            .iter()
            .filter(|r| r.runs() && !self.runs.contains_key(&r.id))
            .cloned()
            .collect();
        for rec in starting {
            self.start(rec);
        }
    }

    fn start(&mut self, rec: Record) {
        let (tx, rx) = mpsc::channel();
        self.starts += 1;
        let run = self.starts;
        let id = rec.id.clone();
        let key = Key::of(&rec);
        let dir = self.dir.clone();
        let events = self.events.clone();
        let spawned = std::thread::Builder::new()
            .name("arakun-widget".into())
            .spawn(move || run_widget(&dir, rec, run, rx, events));
        let live = match spawned {
            Ok(_) => Live::default(),
            Err(e) => Live {
                status: Status::Failing {
                    error: t!("widget-no-thread", error = e.to_string()).into(),
                    last_ok: None,
                },
                ..Live::default()
            },
        };
        self.runs.insert(
            id,
            Run {
                key,
                run,
                tx,
                shown: false,
                sessions: Vec::new(),
                live,
            },
        );
    }

    pub fn get(&self, id: &str) -> Option<&Record> {
        self.records.iter().find(|r| r.id == id)
    }

    /// What `id` shows now; None when it doesn't run (paused or pulled).
    pub fn live(&self, id: &str) -> Option<&Live> {
        self.runs.get(id).map(|r| &r.live)
    }

    /// The widgets that show in `project`'s places: the ones installed in
    /// one of its folders (the project or one of its environments).
    pub fn in_project<'a>(&'a self, folders: &'a [PathBuf]) -> impl Iterator<Item = &'a Record> {
        self.records
            .iter()
            .filter(move |r| folders.contains(&r.project))
    }

    /// Tells each thread whether its widget is on screen now. Only the ones
    /// whose answer changed hear it.
    pub fn show(&mut self, on_screen: &HashSet<String>) {
        for (id, run) in &mut self.runs {
            let shown = on_screen.contains(id);
            if run.shown != shown {
                run.shown = shown;
                let _ = run.tx.send(Cmd::Shown(shown));
            }
        }
    }

    /// The sessions of `id`'s project, sent when they changed.
    pub fn set_sessions(&mut self, id: &str, sessions: Vec<SessionInfo>) {
        if let Some(run) = self.runs.get_mut(id)
            && run.sessions != sessions
        {
            run.sessions = sessions.clone();
            let _ = run.tx.send(Cmd::Sessions(sessions));
        }
    }

    pub fn refresh(&mut self, id: &str) {
        if let Some(run) = self.runs.get(id) {
            let _ = run.tx.send(Cmd::Refresh);
        }
    }

    /// Takes in what a thread drew. True when the widget shows something
    /// else now, so the window redraws only then: a refresh that drew the
    /// same keeps its new time without a redraw.
    pub fn drawn(&mut self, id: &str, run: u64, live: Live) -> bool {
        match self.runs.get_mut(id) {
            Some(r) if r.run == run => {
                let changed = r.live.status != live.status || r.live.block != live.block;
                r.live = live;
                changed
            }
            _ => false,
        }
    }

    /// Whether `run` is the thread `id` runs on now, not one it replaced.
    pub fn is_current(&self, id: &str, run: u64) -> bool {
        self.runs.get(id).is_some_and(|r| r.run == run)
    }
}

/// A widget's thread: loads its files (hashed again), and refreshes it on
/// time while it is on screen, until its sender is dropped.
fn run_widget(
    dir: &Path,
    rec: Record,
    run: u64,
    rx: mpsc::Receiver<Cmd>,
    out: UnboundedSender<Event>,
) {
    let id = rec.id.clone();
    let send = |live: Live| {
        let _ = out.unbounded_send(Event::Drawn {
            id: id.clone(),
            run,
            live,
        });
    };
    let failed = |error: String| Live {
        status: Status::Failing {
            error,
            last_ok: None,
        },
        ..Live::default()
    };
    let (manifest, main) = match Store::open(dir).and_then(|s| s.load(&rec.id)) {
        Ok(loaded) => loaded,
        Err(e) => return send(failed(e)),
    };
    let sessions = Rc::new(RefCell::new(Vec::new()));
    let host = Local {
        project: rec.project.clone(),
        sessions: Box::new({
            let sessions = sessions.clone();
            move || sessions.borrow().clone()
        }),
        notice: Box::new({
            let (out, id) = (out.clone(), id.clone());
            move |title: &str, text: &str| {
                let _ = out.unbounded_send(Event::Notice {
                    id: id.clone(),
                    run,
                    title: title.to_string(),
                    text: text.to_string(),
                });
            }
        }),
        token: Box::new({
            let id = id.clone();
            move |secret: &str| {
                let account = crate::secret_store::account(&store::token_account(&id, secret));
                crate::secret_store::get(&account).ok().flatten()
            }
        }),
    };
    let widget = match Widget::new(manifest, &main, rec.grant.clone(), Box::new(host)) {
        Ok(w) => w,
        Err(e) => return send(failed(e)),
    };
    let mut runner = Runner::new(widget, Instant::now());
    let folder = rec.source.folder.clone();
    let mut stamp = folder.as_deref().map(folder_stamp);
    let mut shown = false;
    loop {
        let now = Instant::now();
        let due = if shown { runner.next() } else { None };
        let poll = (shown && folder.is_some()).then(|| now + FOLDER_POLL);
        let wake = due.into_iter().chain(poll).min();
        let msg = match wake {
            Some(at) => rx.recv_timeout(at.saturating_duration_since(now)),
            None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        match msg {
            Ok(Cmd::Shown(s)) => shown = s,
            Ok(Cmd::Refresh) => runner.refresh_now(Instant::now()),
            Ok(Cmd::Sessions(s)) => *sessions.borrow_mut() = s,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        if shown && let Some(folder) = &folder {
            let now_stamp = folder_stamp(folder);
            if stamp.as_ref() != Some(&now_stamp) {
                stamp = Some(now_stamp);
                let _ = out.unbounded_send(Event::FolderChanged { id: id.clone() });
            }
        }
        if shown && runner.tick(Instant::now()) {
            let block = runner.view(&rec.size);
            send(Live {
                status: runner.status.clone(),
                block,
                last_ok: runner.last_ok(),
            });
        }
    }
}

/// The names, sizes and times of a folder's files: a change in any of them
/// is an edit.
fn folder_stamp(folder: &Path) -> Vec<(String, u64, Option<SystemTime>)> {
    let mut out: Vec<_> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let meta = e.metadata().ok()?;
            Some((
                e.file_name().to_string_lossy().into_owned(),
                meta.len(),
                meta.modified().ok(),
            ))
        })
        .collect();
    out.sort();
    out
}

/// A session as `sessions()` gives it: never its messages.
pub fn session_info(
    title: &str,
    status: crate::model::Status,
    unread: bool,
    agent: &str,
    branch: &str,
) -> SessionInfo {
    use crate::model::Status as S;
    let state = match status {
        S::Working => state::WORKING,
        S::NeedsInput => state::NEEDS_YOU,
        S::Error => state::ERROR,
        // A finished turn the user hasn't read waits on them too.
        S::Idle if unread => state::NEEDS_YOU,
        S::Idle => state::DONE,
    };
    SessionInfo {
        title: title.to_string(),
        state: state.to_string(),
        agent: agent.to_string(),
        branch: branch.to_string(),
    }
}

/// "updated just now", "updated 3 min ago": quiet, and only as exact as a
/// glance needs. It is worked out when the window draws, never on a timer.
pub fn updated(last_ok: Option<SystemTime>, now: SystemTime) -> Option<String> {
    let secs = now.duration_since(last_ok?).map_or(0, |d| d.as_secs());
    Some(
        match secs {
            0..=9 => t!("widget-updated-now"),
            10..=59 => t!("widget-updated-secs", count = secs),
            60..=3599 => t!("widget-updated-mins", count = secs / 60),
            _ => t!("widget-updated-hours", count = secs / 3600),
        }
        .into(),
    )
}

/// Where a widget goes when added: the Workspace panel when it draws there,
/// else its own tab. Never a bar while no bar is drawn: one that only draws
/// there would be added and show nowhere.
pub fn place_for(m: &crate::widget::manifest::Manifest) -> Option<Place> {
    [Place::Workspace, Place::Tab]
        .into_iter()
        .find(|p| p.size_for(m).is_some())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::widget::blocks::{Action, ListRow, Tone};
    use crate::widget::manifest::{Grant, Manifest};
    use crate::widget::sandbox::{self, Failure, GitInfo, Host, Request, Response, Stop, Token};
    use rhai::Map;

    const SESSIONS: [&str; 3] = [
        include_str!("../examples/widgets/sessions/widget.toml"),
        include_str!("../examples/widgets/sessions/main.rhai"),
        include_str!("../examples/widgets/sessions/sample.json"),
    ];
    const STATUS: [&str; 3] = [
        include_str!("../examples/widgets/github-status/widget.toml"),
        include_str!("../examples/widgets/github-status/main.rhai"),
        include_str!("../examples/widgets/github-status/sample.json"),
    ];

    /// A host with made-up answers that remembers where it was sent.
    struct Fake {
        asked: Rc<RefCell<Vec<String>>>,
        answer: String,
    }

    impl Host for Fake {
        fn fetch(&mut self, req: &Request) -> Result<Response, String> {
            self.asked.borrow_mut().push(req.url.clone());
            Ok(Response {
                status: 200,
                body: self.answer.clone().into_bytes(),
            })
        }
        fn read_file(&mut self, _: &str) -> Result<String, String> {
            Err("no files".into())
        }
        fn git(&mut self) -> Option<GitInfo> {
            Some(GitInfo {
                branch: "feature/widgets".into(),
                ..GitInfo::default()
            })
        }
        fn sessions(&mut self) -> Vec<SessionInfo> {
            vec![
                session_info(
                    "Draw widgets",
                    crate::model::Status::Working,
                    false,
                    "Claude",
                    "a",
                ),
                session_info(
                    "Fix tabs",
                    crate::model::Status::NeedsInput,
                    false,
                    "Codex",
                    "b",
                ),
                session_info("Notes", crate::model::Status::Idle, true, "Droid", "c"),
                session_info("Release", crate::model::Status::Idle, false, "Droid", "d"),
            ]
        }
        fn notice(&mut self, _: &str, _: &str) {}
        fn token(&mut self, _: &str) -> Token {
            Token::Missing
        }
    }

    fn widget(files: [&str; 3], src: &str, answer: &str) -> (Widget, Rc<RefCell<Vec<String>>>) {
        let m = Manifest::parse(files[0]).unwrap();
        let grant = Grant::of(&m);
        let asked = Rc::new(RefCell::new(Vec::new()));
        let host = Fake {
            asked: asked.clone(),
            answer: answer.into(),
        };
        (Widget::new(m, src, grant, Box::new(host)).unwrap(), asked)
    }

    fn preview(files: [&str; 3], size: &str) -> Block {
        let m = Manifest::parse(files[0]).unwrap();
        sandbox::preview(m, files[1], files[2], size).unwrap()
    }

    fn stack(b: Block) -> Vec<Block> {
        match b {
            Block::Stack(c) => c,
            other => panic!("not a stack: {other:?}"),
        }
    }

    fn list(b: &Block) -> &[ListRow] {
        match b {
            Block::List(rows) => rows,
            other => panic!("not a list: {other:?}"),
        }
    }

    #[test]
    fn both_examples_pass_the_install_checks() {
        for (i, files) in [SESSIONS, STATUS].into_iter().enumerate() {
            let mut f = crate::widget::manifest::Files::new();
            for (name, text) in store_names().into_iter().zip(files) {
                f.insert(name.into(), text.as_bytes().to_vec());
            }
            let dir = std::env::temp_dir()
                .join(format!("arakun-widget-example-{}-{i}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            let mut s = Store::open(&dir).unwrap();
            let rec = s
                .install_local(Path::new("/x"), &f, Place::Workspace, "/p".into())
                .unwrap()
                .clone();
            assert_eq!(rec.size, "wide");
            assert!(rec.source.is_local() && !rec.source.verified);
            s.set_size(&rec.id, "small").unwrap();
            s.move_to(&rec.id, Place::Tab).unwrap();
            s.remove(&rec.id).unwrap();
            std::fs::remove_dir_all(&dir).ok();
        }
    }

    fn store_names() -> [&'static str; 3] {
        crate::widget::manifest::REQUIRED
    }

    #[test]
    fn sessions_draws_the_branch_the_states_and_who_waits() {
        let c = stack(preview(SESSIONS, "wide"));
        let Block::Row(head) = &c[0] else { panic!() };
        assert_eq!(
            head[0],
            Block::Badge {
                text: "feature/widgets".into(),
                tone: Tone::Plain
            }
        );
        assert!(
            matches!(&head[1], Block::Stat { value, tone: Tone::Attention, .. } if value == "1")
        );
        let rows = list(&c[1]);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].dot, Some(Tone::Link));
        assert_eq!(rows[1].dot, Some(Tone::Attention));
        assert_eq!(rows[1].detail, "needs you");
        assert_eq!(rows[2].dot, Some(Tone::Success));

        let small = stack(preview(SESSIONS, "small"));
        assert!(matches!(&small[0], Block::Stat { .. }));
        assert!(list(&small[1]).iter().all(|r| r.detail.is_empty()));
        assert!(matches!(preview(SESSIONS, "tab"), Block::Stack(_)));
    }

    #[test]
    fn sessions_refreshes_from_git_and_sessions_only() {
        let (mut w, asked) = widget(SESSIONS, SESSIONS[1], "");
        let state = w.refresh(&Map::new().into()).unwrap();
        assert!(asked.borrow().is_empty(), "no network");
        let c = stack(w.view(&state, "wide").unwrap());
        let rows = list(&c[1]);
        assert_eq!(rows.len(), 4);
        // Unread counts as waiting on you.
        assert_eq!(rows[2].detail, "needs you");
        assert!(
            matches!(&c[0], Block::Row(h) if matches!(&h[1], Block::Stat { value, .. } if value == "2"))
        );
    }

    const SUMMARY: &str = r#"{
        "page": {"updated_at": "2026-11-28T10:00:00Z"},
        "status": {"indicator": "major", "description": "Partial System Outage"},
        "components": [
            {"name": "Git Operations", "status": "operational"},
            {"name": "Actions", "status": "major_outage"},
            {"name": "Pages", "status": "degraded_performance"},
            {"name": "Everything", "status": "partial_outage", "group": true}
        ]
    }"#;

    #[test]
    fn github_status_draws_the_status_and_what_is_down() {
        let c = stack(preview(STATUS, "wide"));
        let Block::Row(head) = &c[0] else { panic!() };
        assert_eq!(
            head[0],
            Block::Badge {
                text: "Minor issues".into(),
                tone: Tone::Attention
            }
        );
        assert!(
            matches!(&head[1], Block::Link { url, .. } if url == "https://www.githubstatus.com")
        );
        let rows = list(&c[1]);
        assert_eq!(rows[1].title, "Pages");
        assert_eq!(rows[1].detail, "partial outage");

        let small = stack(preview(STATUS, "small"));
        assert!(matches!(small[0], Block::Badge { .. }));
        assert!(list(&small[1]).iter().all(|r| r.detail.is_empty()));
    }

    #[test]
    fn github_status_fetches_its_summary() {
        let (mut w, asked) = widget(STATUS, STATUS[1], SUMMARY);
        let state = w.refresh(&Map::new().into()).unwrap();
        assert_eq!(
            *asked.borrow(),
            ["https://www.githubstatus.com/api/v2/summary.json"]
        );
        let c = stack(w.view(&state, "wide").unwrap());
        let rows = list(&c[1]);
        let names: Vec<&str> = rows.iter().map(|r| r.title.as_str()).collect();
        assert_eq!(
            names,
            ["Actions", "Pages"],
            "groups and operational left out"
        );
        assert_eq!(rows[0].dot, Some(Tone::Error));

        let calm = SUMMARY
            .replace("major_outage", "operational")
            .replace("degraded_performance", "operational")
            .replace("\"major\"", "\"none\"");
        let (mut w, _) = widget(STATUS, STATUS[1], &calm);
        let state = w.refresh(&Map::new().into()).unwrap();
        let c = stack(w.view(&state, "small").unwrap());
        assert_eq!(
            c[1],
            Block::Text {
                text: "All systems operational".into(),
                tone: Tone::Success
            }
        );
    }

    #[test]
    fn github_status_can_reach_no_other_host() {
        for url in [
            "https://api.github.com/",
            "https://githubstatus.com/api/v2/summary.json",
            "http://www.githubstatus.com/",
        ] {
            let src = format!(
                r#"fn refresh(s) {{ try {{ fetch("{url}") }} catch {{}} ; #{{}} }}
                   fn view(s, z) {{ empty("") }}"#
            );
            let (mut w, asked) = widget(STATUS, &src, SUMMARY);
            let r = w.refresh(&Map::new().into());
            assert!(asked.borrow().is_empty(), "{url} was reached");
            if url.starts_with("https://") {
                assert!(
                    matches!(&r, Err(Failure::Stop(Stop::Denied(why))) if why.contains("did not allow")),
                    "{url}: {r:?}"
                );
            }
        }
    }

    #[test]
    fn a_button_names_an_action_the_app_asks_about() {
        let b = Block::Button {
            label: "Fix".into(),
            action: Action::StartSession {
                prompt: "Fix the build".into(),
            },
        };
        assert_eq!(b.actions()[0].ask(), "Start a session with: Fix the build");
    }

    #[test]
    fn a_widget_that_only_draws_in_a_bar_has_no_place() {
        let only_bar = STATUS[0].replace(r#"sizes = ["#, r#"sizes = ["bar"] # "#);
        let m = Manifest::parse(&only_bar).unwrap();
        assert_eq!(m.widget.sizes, ["bar"]);
        assert_eq!(place_for(&m), None);
    }

    #[test]
    fn updated_is_quiet() {
        let now = SystemTime::now();
        assert_eq!(updated(None, now), None);
        assert_eq!(updated(Some(now), now).unwrap(), "updated just now");
        let ago = |s| Some(now - Duration::from_secs(s));
        assert_eq!(updated(ago(42), now).unwrap(), "updated 42 s ago");
        assert_eq!(updated(ago(300), now).unwrap(), "updated 5 min ago");
        assert_eq!(updated(ago(7200), now).unwrap(), "updated 2 h ago");
    }

    #[test]
    fn a_thread_starts_once_and_restarts_on_a_change() {
        let dir = std::env::temp_dir().join(format!("arakun-widget-runs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut f = crate::widget::manifest::Files::new();
        for (name, text) in store_names().into_iter().zip(SESSIONS) {
            f.insert(name.into(), text.as_bytes().to_vec());
        }
        Store::open(&dir)
            .unwrap()
            .install_local(Path::new("/x"), &f, Place::Workspace, "/p".into())
            .unwrap();
        let (mut runs, _rx) = Runs::new(dir.clone());
        runs.reload();
        let first = runs.runs["arakun/sessions"].run;
        runs.reload();
        assert_eq!(
            runs.runs["arakun/sessions"].run, first,
            "same files, same thread"
        );
        Store::open(&dir)
            .unwrap()
            .set_size("arakun/sessions", "small")
            .unwrap();
        runs.reload();
        assert_ne!(runs.runs["arakun/sessions"].run, first);
        assert!(
            !runs.drawn("arakun/sessions", first, Live::default()),
            "an old thread"
        );
        assert!(!runs.is_current("arakun/sessions", first));
        let now = runs.runs["arakun/sessions"].run;
        let ready = |last_ok| Live {
            status: Status::Ready,
            block: Some(Block::Empty("No sessions".into())),
            last_ok,
        };
        assert!(runs.drawn("arakun/sessions", now, ready(None)));
        let later = Some(SystemTime::now());
        assert!(
            !runs.drawn("arakun/sessions", now, ready(later)),
            "only the time changed"
        );
        assert_eq!(runs.live("arakun/sessions").unwrap().last_ok, later);
        Store::open(&dir)
            .unwrap()
            .remove("arakun/sessions")
            .unwrap();
        runs.reload();
        assert!(runs.runs.is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }
}
