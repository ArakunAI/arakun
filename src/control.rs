//! `arakun <command>` talks to the running app over a Unix socket, so scripts,
//! terminals and agents inside arakun can open pages, files and terminals in their
//! own environment. One JSON line goes each way. Windows 10 and later have the same
//! AF_UNIX sockets; `uds_windows` exposes them, as std only does on Unix.
//!
//! The app exports `ARAKUN_SOCKET` and puts a `arakun` shim first on `PATH` for
//! everything it spawns, so the command works in its terminals and agents even
//! when arakun is not installed.

use std::io::{BufRead as _, BufReader, Read as _, Write as _};
#[cfg(unix)]
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use futures::channel::{mpsc, oneshot};
#[cfg(windows)]
use uds_windows::{UnixListener, UnixStream};

use arakun_core::automation::cli as automation;
pub(crate) use arakun_core::cli::is_help;
pub use arakun_core::control_message::{ActionRequest, Reply, Request};

pub type Incoming = (Request, oneshot::Sender<Reply>);

pub fn socket_path() -> PathBuf {
    if let Some(p) = std::env::var_os("ARAKUN_SOCKET") {
        return p.into();
    }
    // A separate state file (a second, test instance) gets its own socket.
    if let Some(state) = std::env::var_os("ARAKUN_STATE") {
        return PathBuf::from(state).with_extension("sock");
    }
    runtime_dir().join("control.sock")
}

/// The socket sandboxed agents get instead (`crate::agent::sandbox`), in a folder
/// of its own so a sandbox can show it without the main one.
pub fn sandbox_socket_path() -> PathBuf {
    let main = socket_path();
    let dir = main.parent().unwrap_or(Path::new(".")).join("sandbox");
    let name = main.file_name().map_or_else(
        || "control.sock".into(),
        |n| n.to_string_lossy().into_owned(),
    );
    dir.join(name)
}

/// Where the `arakun` shim is, when there is one.
pub fn shim_dir() -> Option<PathBuf> {
    let bin = shim_path();
    bin.is_dir().then_some(bin)
}

fn shim_path() -> PathBuf {
    shim_path_for(std::env::var_os("ARAKUN_STATE"), runtime_dir)
}

/// A second instance with its own state (`arakun dev`) links its own shim,
/// beside its socket, so it doesn't replace the daily app's.
fn shim_path_for(state: Option<std::ffi::OsString>, runtime: impl FnOnce() -> PathBuf) -> PathBuf {
    state
        .map(|state| PathBuf::from(state).with_extension("runtime"))
        .unwrap_or_else(runtime)
        .join("bin")
}

/// Whether a sandboxed agent may send `req`: only commands that show it things
/// or tell the user, never one that runs or opens something outside.
pub fn sandbox_allows(req: &Request) -> Result<(), String> {
    // Not the browser's debugging port, when one is open: a page there could drive the
    // browser outside the sandbox.
    let web = |u: &str| {
        (u.starts_with("http://") || u.starts_with("https://"))
            && !crate::browser::is_debug_endpoint(u)
    };
    let arg = |i: usize| req.args.get(i).map_or("", String::as_str);
    let ok = match req.cmd.as_str() {
        // Asking the user for a secret shows a card; the value stays outside.
        "logs" | "notify" | "ls" | "rename" | "show" | "focus" | "secret" => true,
        // The action gate refuses a sandboxed agent's every action for now.
        "action" => true,
        // A captain's commands for its own workers. The window checks who
        // asks and for what (`Shell::sandboxed_agent`); answering a worker's
        // permission request and listing every session stay with the person.
        "agent" => matches!(arg(0), "new" | "send" | "stop" | "log" | "status"),
        // Every remove waits for a person to allow it in the window.
        "marketplace" => arg(0) == "remove",
        // `--yes` deletes folders outside the sandbox.
        "clean" => arg(0) == crate::cleanup::cli::LIST,
        // An automation runs outside the sandbox, so it may only read them.
        "automation" => matches!(arg(0), "list" | "show" | "history"),
        // Asking for the check is fine; setting it would run a command outside.
        "check" => arg(0).is_empty(),
        // A file:// page could show it what the sandbox hides.
        "browse" => web(arg(0)),
        "page" => match arg(1) {
            "open" => web(arg(2)),
            // A screenshot to a path of its choosing would write outside.
            "screenshot" | "shot" => arg(2).is_empty(),
            _ => true,
        },
        // A file tab, not the file's default app.
        "open" => {
            crate::explorer::file_kind(Path::new(arg(0))) != crate::explorer::FileKind::External
        }
        _ => false,
    };
    if ok {
        return Ok(());
    }
    // These are refused by their subcommand: some of them get through.
    let command = match req.cmd.as_str() {
        cmd @ ("agent" | "automation") if !arg(0).is_empty() => format!("{cmd} {}", arg(0)),
        "clean" => "clean --yes".into(),
        cmd => cmd.to_string(),
    };
    Err(format!(
        "`arakun {command}` is not available to a sandboxed agent: it would act outside the sandbox"
    ))
}

pub(crate) fn runtime_dir() -> PathBuf {
    #[cfg(windows)]
    return crate::state::data_dir();
    #[cfg(not(windows))]
    std::env::var_os("XDG_RUNTIME_DIR")
        .map(|d| PathBuf::from(d).join("arakun"))
        .unwrap_or_else(crate::state::data_dir)
}

/// Sets up what children inherit: `ARAKUN_SOCKET`, no `ARAKUN_SESSION`, git's
/// `GIT_NOTES_REWRITE_REF` for authorship notes, and a `arakun` shim pointing at
/// this binary first on `PATH`. Call before any thread starts.
pub fn export_env() {
    let socket = socket_path();
    let bin = shim_path();
    let linked = std::env::current_exe().ok().is_some_and(|exe| {
        let _ = std::fs::create_dir_all(&bin);
        link_shim(&exe, &bin)
    });
    // SAFETY: called first thing in `main`, before the app starts any thread.
    unsafe {
        std::env::set_var("ARAKUN_SOCKET", &socket);
        // Started from an agent's shell, the window would hand that session
        // to its own terminals, and `arakun agent new` there would claim it.
        std::env::remove_var(crate::agent::SESSION_VAR);
        // Nor the token that names a sandboxed session on the sandbox socket.
        std::env::remove_var(crate::agent::caller::VAR);
        // Git run by an agent or in a terminal copies the authorship note
        // when it amends or rebases a commit. A value of the user's own stays.
        if std::env::var_os(crate::vcs::note::REWRITE_VAR).is_none() {
            std::env::set_var(crate::vcs::note::REWRITE_VAR, crate::vcs::note::REF);
        }
        if linked {
            let path = std::env::var_os("PATH").unwrap_or_default();
            let mut dirs = vec![bin];
            dirs.extend(std::env::split_paths(&path).filter(|d| !d.ends_with("arakun/bin")));
            if let Ok(joined) = std::env::join_paths(dirs) {
                std::env::set_var("PATH", joined);
            }
        }
    }
}

#[cfg(unix)]
fn link_shim(exe: &Path, bin: &Path) -> bool {
    let shim = bin.join("arakun");
    let _ = std::fs::remove_file(&shim);
    std::os::unix::fs::symlink(exe, &shim).is_ok()
}

/// A symlink needs Developer Mode or an elevated process on Windows; a hard link to the
/// running binary needs neither, and a copy covers a binary on another drive. The shim
/// another arakun is running from cannot be replaced, and is the same binary anyway.
#[cfg(windows)]
fn link_shim(exe: &Path, bin: &Path) -> bool {
    let shim = bin.join("arakun.exe");
    let same = |a: &Path, b: &Path| {
        let (Ok(a), Ok(b)) = (std::fs::metadata(a), std::fs::metadata(b)) else {
            return false;
        };
        a.len() == b.len() && a.modified().ok() == b.modified().ok()
    };
    if same(exe, &shim) {
        return true;
    }
    if std::fs::remove_file(&shim).is_err() && shim.exists() {
        return true;
    }
    std::fs::hard_link(exe, &shim).is_ok() || std::fs::copy(exe, &shim).is_ok()
}

/// Listens for commands; `None` when another arakun already answers on the socket.
/// Two copies on one state don't race to clear a stale socket here: only the
/// one holding the state's lock (`claim`) starts a window.
pub fn serve() -> Option<mpsc::UnboundedReceiver<Incoming>> {
    let path = socket_path();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let listener = match crate::private_socket::bind(&path) {
        Ok(l) => l,
        Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
            if UnixStream::connect(&path).is_ok() {
                eprintln!("arakun: another instance answers on {}", path.display());
                return None;
            }
            // Left behind by a crash.
            let _ = std::fs::remove_file(&path);
            crate::private_socket::bind(&path)
                .map_err(|e| eprintln!("arakun: control socket {}: {e}", path.display()))
                .ok()?
        }
        Err(e) => {
            eprintln!("arakun: control socket {}: {e}", path.display());
            return None;
        }
    };
    SERVING.store(true, Ordering::Relaxed);
    let (tx, rx) = mpsc::unbounded();
    serve_on(listener, tx.clone(), false, "arakun-control").ok()?;
    serve_sandboxed(tx);
    Some(rx)
}

fn serve_on(
    listener: UnixListener,
    tx: mpsc::UnboundedSender<Incoming>,
    sandboxed: bool,
    name: &str,
) -> std::io::Result<()> {
    std::thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            crate::accept::serve(
                listener.incoming(),
                CONNECTIONS,
                "arakun-control-conn",
                || false,
                |stream| {
                    let tx = tx.clone();
                    move || answer(stream, tx, sandboxed)
                },
            );
        })
        .map(|_| ())
}

/// The second socket, for sandboxed agents; without it they only lose `arakun`.
fn serve_sandboxed(tx: mpsc::UnboundedSender<Incoming>) {
    let path = sandbox_socket_path();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    // Only one instance gets here (it holds the main socket), so an old one is stale.
    let _ = std::fs::remove_file(&path);
    match crate::private_socket::bind(&path) {
        Ok(listener) => {
            let _ = serve_on(listener, tx, true, "arakun-control-sandbox");
        }
        Err(e) => eprintln!("arakun: sandbox control socket {}: {e}", path.display()),
    }
}

/// Commands from the user's own processes; each is one line and its reply.
const CONNECTIONS: crate::accept::Limits = crate::accept::Limits {
    total: 64,
    per_peer: 64,
};

static SERVING: AtomicBool = AtomicBool::new(false);
/// A project to add once the window is up, from `arakun <dir>` when arakun was not running.
static OPEN_AT_START: OnceLock<PathBuf> = OnceLock::new();

pub fn open_at_start() -> Option<PathBuf> {
    OPEN_AT_START.get().cloned()
}

/// Removes the socket on a clean exit, if this process created it.
pub fn cleanup() {
    if SERVING.load(Ordering::Relaxed) {
        let _ = std::fs::remove_file(socket_path());
        let _ = std::fs::remove_file(sandbox_socket_path());
    }
}

fn answer(stream: UnixStream, tx: mpsc::UnboundedSender<Incoming>, sandboxed: bool) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut line = String::new();
    let read = BufReader::new((&stream).take(1 << 20)).read_line(&mut line);
    let reply = match read.map_err(|e| e.to_string()).and_then(|_| {
        let mut req =
            serde_json::from_str::<Request>(&line).map_err(|e| format!("bad request: {e}"))?;
        if sandboxed {
            sandbox_allows(&req)?;
        }
        req.sandboxed = sandboxed;
        Ok(req)
    }) {
        Ok(req) => {
            let (done, wait) = oneshot::channel();
            if tx.unbounded_send((req, done)).is_err() {
                Reply::err("arakun is shutting down")
            } else {
                futures::executor::block_on(wait)
                    .unwrap_or_else(|_| Reply::err("arakun did not answer"))
            }
        }
        Err(e) => Reply::err(e),
    };
    let mut stream = stream;
    let _ = writeln!(
        stream,
        "{}",
        serde_json::to_string(&reply).unwrap_or_default()
    );
}

const HELP_TITLE: &str = "\
arakun — command line for the running arakun window

Usage:
";

/// `arakun help`; `all` adds the commands for Arakun itself and its tests.
fn help_text(all: bool) -> String {
    let extra: &[&str] = &[
        #[cfg(feature = "coderlabs")]
        HELP_CODERLABS,
        #[cfg(feature = "canvas")]
        HELP_CANVAS,
        #[cfg(feature = "bots")]
        HELP_BOTS,
        #[cfg(feature = "coderlabs")]
        crate::lab::HELP,
        #[cfg(feature = "team")]
        crate::team::HELP,
    ];
    help_with(all, &extra.concat())
}

/// `arakun help` with `extra`, the commands of the private builds.
fn help_with(all: bool, extra: &str) -> String {
    let more = if all {
        ""
    } else {
        "arakun help --all also lists the commands Arakun runs itself.\n"
    };
    format!(
        "{HELP_TITLE}{}{extra}{HELP_END}{more}",
        crate::cli::list(all)
    )
}

/// `arakun help` line of the bots (the experimental `bots` build).
#[cfg(feature = "bots")]
const HELP_BOTS: &str = "\
  arakun bot <command>         bots and their items, experimental (ls, show,
                             create, item …); arakun bot help lists them
";

/// `arakun help` lines of the Canvas tab (the local `canvas` build).
#[cfg(feature = "canvas")]
const HELP_CANVAS: &str = "\
  arakun canvas <command>      read and edit canvases on canvas.arakun.ai, for
                             agents (ls, show, cat, new, edit, apply, shot, …);
                             arakun canvas --help lists them
  arakun canvas <source>       open the Canvas tab on a canvas: its
                             https://canvas.arakun.ai/<id> URL (live and
                             editable), a folder with canvas.json, a JSON
                             (Doop's get_canvas, or a list of frames), an .html, or a Doop canvas URL (read with
                             the agent key in DOOP_KEY or
                             ~/.config/arakun/doop_key, from doop.design,
                             doop.arakun.dev or an instance signed in to in
                             the Doop tab)
  arakun canvas --stats        frame times of the canvas while it last moved, and
                             what its animations cost since the last --stats
  arakun canvas --bench [zoom] [px/s]
                             pan by itself over every frame (default 0.3 and
                             2400 px/s), to measure frame times with --stats
";

/// `arakun help` lines of the commands only some builds have.
#[cfg(feature = "coderlabs")]
const HELP_CODERLABS: &str = "\
  arakun voz [on|off]          start or end a voice call with the island's
                             assistant (no word flips it; so does a click on
                             the island's raccoon)
";

const HELP_END: &str = "
Commands act on the environment the current directory belongs to.
-s, --side shows the tab in the pane beside the active one.
-h, --help after a command prints its usage. A prompt, message or command line
that starts with a dash needs -- before it (arakun notify -- -1 test failed).
";

enum Cli {
    /// Not a CLI invocation: start the app.
    App,
    /// Start the app with this project added (arakun was not running).
    AppWith(PathBuf),
    Exit(i32),
}

/// Handles `arakun <command>`; returns `false` when the app should start.
pub fn run_cli() -> bool {
    let open = match cli(std::env::args().skip(1).collect()) {
        Cli::App => None,
        Cli::AppWith(dir) => Some(dir),
        Cli::Exit(code) => std::process::exit(code),
    };
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
    let req = match &open {
        Some(dir) => Request {
            cmd: "add".into(),
            args: vec![dir.display().to_string()],
            cwd,
            side: false,
            action: None,
            sandboxed: false,
            held: Vec::new(),
        },
        None => Request {
            cmd: "focus".into(),
            args: Vec::new(),
            cwd,
            side: false,
            action: None,
            sandboxed: false,
            held: Vec::new(),
        },
    };
    let lock = crate::state::lock_path();
    match claim(&lock, &socket_path(), &req, CLAIM_WAIT) {
        Claim::Owner(file) => {
            let _ = OWNER.set(file);
        }
        Claim::Unlocked => {}
        Claim::HandedOff(reply) if reply.ok || req.cmd == "focus" => {
            // An older Arakun doesn't know `focus`; it is running all the same.
            if reply.ok && !reply.message.is_empty() {
                println!("{}", reply.message);
            } else {
                println!("arakun is already running");
            }
            std::process::exit(0);
        }
        // The project could not be added there (say, the folder is gone).
        Claim::HandedOff(reply) => {
            eprintln!("arakun: {}", reply.message);
            std::process::exit(1);
        }
        Claim::Busy => {
            eprintln!(
                "arakun: another Arakun holds {} and does not answer; quit it first, \
                 or set ARAKUN_STATE to run one with its own state",
                lock.display()
            );
            std::process::exit(1);
        }
    }
    if let Some(dir) = open {
        let _ = OPEN_AT_START.set(dir);
    }
    false
}

/// The state lock, held until this process exits; the system lets go of it
/// even after a crash.
static OWNER: OnceLock<std::fs::File> = OnceLock::new();

/// How long a second launch waits for the Arakun holding the state to answer
/// on its socket (it may still be starting) or to quit (`arakun restart`).
const CLAIM_WAIT: Duration = Duration::from_secs(10);

/// What starting the app found about the state it would use.
#[derive(Debug)]
enum Claim {
    /// This process loads and saves the state until it exits.
    Owner(std::fs::File),
    /// The lock could not be taken at all (say, a file system without
    /// locks): start as before rather than not at all.
    Unlocked,
    /// Another Arakun holds the state and took the request.
    HandedOff(Reply),
    /// Another Arakun holds the state and did not answer in time.
    Busy,
}

/// Takes the state's lock, or hands `req` to the Arakun that holds it. Two
/// windows on one state would each save over the other's projects on quit and
/// run the same schedules and rules twice.
fn claim(lock: &Path, socket: &Path, req: &Request, wait: Duration) -> Claim {
    let deadline = Instant::now() + wait;
    loop {
        match try_lock(lock) {
            Ok(Some(file)) => return Claim::Owner(file),
            Ok(None) => {}
            Err(e) => {
                eprintln!("arakun: could not lock {}: {e}", lock.display());
                return Claim::Unlocked;
            }
        }
        // A window that takes the connection but hangs must not hold this
        // launch past its deadline.
        let left = deadline
            .saturating_duration_since(Instant::now())
            .max(Duration::from_millis(200));
        if let Ok(reply) = send_within(socket, req, left) {
            return Claim::HandedOff(reply);
        }
        if Instant::now() >= deadline {
            return Claim::Busy;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// The open lock file when this process got the lock, `None` when another
/// one holds it.
fn try_lock(path: &Path) -> std::io::Result<Option<std::fs::File>> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(std::fs::TryLockError::WouldBlock) => Ok(None),
        Err(std::fs::TryLockError::Error(e)) => Err(e),
    }
}

fn cli(args: Vec<String>) -> Cli {
    cli_with(args, &send)
}

/// The window's answer to a request, or why there is none.
type Sender<'a> = &'a dyn Fn(&Request) -> std::io::Result<Reply>;

/// `cli`, asking the window through `send`, which tests stand in for.
fn cli_with(args: Vec<String>, send: Sender) -> Cli {
    let Some(first) = args.first() else {
        // One window: launching it again (the app launcher) shows the running one,
        // hidden or not, rather than starting a second Arakun.
        let req = Request {
            cmd: "show".into(),
            args: Vec::new(),
            cwd: PathBuf::from("/"),
            side: false,
            action: None,
            sandboxed: false,
            held: Vec::new(),
        };
        return match send(&req) {
            Ok(reply) if reply.ok => Cli::Exit(0),
            _ => Cli::App,
        };
    };
    // Needs no display or running window, so the release workflow can run the
    // packaged binary with it.
    if first == "--version" || first == "-V" {
        println!("arakun {}", env!("ARAKUN_VERSION"));
        return Cli::Exit(0);
    }
    // Agents start it; it talks MCP on stdio, not to a person.
    if first == "mcp" {
        return Cli::Exit(crate::secret_mcp::serve());
    }
    if first == "mem" {
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
        return Cli::Exit(crate::memory::cli(&args[1..], &cwd));
    }
    #[cfg(feature = "bots")]
    if let Some(code) = crate::bots::gate::judge_arakun(&args) {
        return Cli::Exit(code);
    }
    // `bot chat` opens a chat in the window; the rest work on the files.
    #[cfg(feature = "bots")]
    if first == "bot" && args.get(1).is_none_or(|a| a != "chat") {
        return Cli::Exit(crate::bots::cli::main(&args[1..]));
    }
    // Git in the folder it is called from: no window needed.
    if first == "vcs" {
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
        return Cli::Exit(crate::vcs::cli::main(&args[1..], &cwd));
    }
    #[cfg(feature = "team")]
    if first == "team" {
        return Cli::Exit(crate::team::cli(&args[1..]));
    }
    if first == "github" {
        return Cli::Exit(crate::github::cli(&args[1..]));
    }
    if first == "linear" {
        return Cli::Exit(crate::linear::cli::run(&args[1..]));
    }
    if first == "notices" {
        return Cli::Exit(crate::notices::cli(&args[1..]));
    }
    if first == "seat" {
        return Cli::Exit(crate::agent::seats::cli(&args[1..]));
    }
    // `arakun canvas ls|show|edit|…` talks to the canvas server, not the window;
    // `arakun canvas <source>` still opens the tab below.
    #[cfg(feature = "canvas")]
    if first == "canvas" && arakun_canvas::cli::handles(&args[1..]) {
        return Cli::Exit(arakun_canvas::cli::run(&args[1..]));
    }
    if first == "artifact" {
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
        return Cli::Exit(crate::artifacts::cli::run(&args[1..], &cwd));
    }
    if first == "iso" {
        // Scripts and habits from before the Artifacts tab get told where it went.
        eprintln!("arakun: iso was replaced by arakun artifact; see arakun artifact help");
        return Cli::Exit(2);
    }
    #[cfg(feature = "coderlabs")]
    if first == "lab" {
        return Cli::Exit(crate::lab::cli(&args[1..]));
    }
    if first == "update" {
        return Cli::Exit(crate::update::cli(&args[1..]));
    }
    if first == "shrink" {
        return Cli::Exit(crate::shrink::cli(&args[1..]));
    }
    if first == "doctor" {
        return Cli::Exit(crate::doctor::cli(&args[1..]));
    }
    if first == "usage" && args.get(1).is_some_and(|a| a == "where") {
        return Cli::Exit(crate::usage_where::cli(&args[2..]));
    }
    if first == "usage" {
        return Cli::Exit(crate::agent::ledger::cli(&args[1..]));
    }
    if first == "fetch" || first == "crawl" {
        return Cli::Exit(crate::fetch::cli(&args[1..], first == "crawl"));
    }
    if first == "agent-host" {
        return Cli::Exit(crate::headless::host_main(&args[1..]));
    }
    #[cfg(feature = "bots")]
    if first == "server"
        && let Some(code) = crate::bots::gate::only_in_window()
    {
        return Cli::Exit(code);
    }
    if first == "server" {
        return Cli::Exit(crate::server::cli(&args[1..]));
    }
    if first == "island-host" {
        return Cli::Exit(crate::island_host::main());
    }
    if first == "dev" {
        return match crate::dev::cli(&args[1..]) {
            Some(code) => Cli::Exit(code),
            None => cli_with(args[1..].to_vec(), send),
        };
    }
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
    let (side, rest) = side_flag(first, &args[1..]);
    // Help comes before anything runs: `arakun notify --help` sent a
    // notification that said `--help`, and `arakun agent run --help` started
    // a paid run with it as the prompt.
    if usage_of(first).is_some() && rest.first().is_some_and(|a| is_help(a)) {
        return stopped(first, Stop::Help);
    }
    if matches!(first.as_str(), "agent" | "action" | "automation")
        && rest.get(1).is_some_and(|a| is_help(a))
    {
        let sub = format!("{first} {}", rest[0]);
        return match crate::cli::help(&sub) {
            Some(help) => {
                print!("{help}");
                Cli::Exit(0)
            }
            None => stopped(first, Stop::Help),
        };
    }
    // `browse -b`: add the tab without switching to it, so an agent can show a
    // page while the person keeps working in another tab.
    let (background, rest) = match rest.split_first() {
        Some((flag, tail))
            if first == "browse" && matches!(flag.as_str(), "-b" | "--background") =>
        {
            (true, tail.to_vec())
        }
        _ => (false, rest),
    };
    // These take no flags of their own: a dash there is a typo, unless `--`
    // comes first to let a message or a name start with one.
    let rest = if NO_FLAGS.contains(&first.as_str()) {
        match payload(&rest) {
            Ok(rest) => rest.to_vec(),
            Err(stop) => return stopped(first, stop),
        }
    } else {
        rest
    };
    // `agent start` is `agent new`, `agent run` or `server new`, by where it starts.
    let rest = match rest.split_first() {
        Some((sub, tail)) if first == "agent" && sub == "start" => match start_args(tail) {
            Ok(Start::Here(args)) => args,
            #[cfg(feature = "bots")]
            Ok(Start::Server(_)) if let Some(code) = crate::bots::gate::only_in_window() => {
                return Cli::Exit(code);
            }
            Ok(Start::Server(args)) => return Cli::Exit(crate::server::cli(&args)),
            Err(stop) => return stopped("agent start", stop),
        },
        _ => rest,
    };
    #[cfg(feature = "bots")]
    if first == "agent"
        && rest.first().is_some_and(|a| a == "run")
        && let Some(code) = crate::bots::gate::only_in_window()
    {
        return Cli::Exit(code);
    }
    #[cfg(feature = "bots")]
    let held = crate::bots::gate::carried();
    #[cfg(not(feature = "bots"))]
    let held = Vec::new();
    let request = |cmd: &str, args: Vec<String>| Request {
        cmd: cmd.into(),
        args,
        cwd: cwd.clone(),
        side,
        action: None,
        sandboxed: false,
        held: held.clone(),
    };
    let req = match first.as_str() {
        #[cfg(feature = "bots")]
        "bot" => {
            let env_bot = std::env::var(crate::bots::session::ENV_VAR).ok();
            let env_bot = env_bot.as_deref().filter(|s| !s.is_empty());
            match crate::bots::cli::chat_args(&rest[1..], &crate::bots::store::root(), env_bot) {
                Ok(args) => request("bot", args),
                Err(crate::bots::cli::Fail::Usage(m)) => {
                    eprintln!("arakun bot: {m}\n\n{}", crate::bots::cli::HELP);
                    return Cli::Exit(2);
                }
                Err(crate::bots::cli::Fail::Error(m)) => {
                    eprintln!("arakun bot: {m}");
                    return Cli::Exit(1);
                }
            }
        }
        "help" | "-h" | "--help" => match rest.as_slice() {
            [] => {
                print!("{}", help_text(false));
                return Cli::Exit(0);
            }
            [all] if all == "--all" => {
                print!("{}", help_text(true));
                return Cli::Exit(0);
            }
            _ => return usage("arakun help [--all]"),
        },
        #[cfg(feature = "canvas")]
        "canvas" => match rest.as_slice() {
            [flag] if flag == "--stats" => request("canvas", vec![flag.clone()]),
            [flag, rest @ ..]
                if flag == "--bench"
                    && rest.len() <= 2
                    && rest.iter().all(|a| a.parse::<f32>().is_ok()) =>
            {
                request("canvas", args_with(flag, rest))
            }
            [source] if source.starts_with("http://") || source.starts_with("https://") => {
                request("canvas", vec![source.clone()])
            }
            [source] => match crate::platform::canonicalize(cwd.join(source)) {
                Ok(path) => request("canvas", vec![path.display().to_string()]),
                Err(e) => return fail(&format!("{source}: {e}")),
            },
            _ => {
                return usage(
                    "arakun canvas <file.json | folder | file.html | doop url> | --stats",
                );
            }
        },
        "browse" => match rest.as_slice() {
            [target] if background => request(
                "browse",
                vec![browse_target(&cwd, target), "background".into()],
            ),
            [target] => request("browse", vec![browse_target(&cwd, target)]),
            _ => return stopped(first, Stop::Usage),
        },
        "palette" if rest.is_empty() => request("palette", Vec::new()),
        "palette" => return stopped(first, Stop::Usage),
        "open" => match rest.as_slice() {
            [file] => match resolve_file(&cwd, file) {
                Ok((path, line)) => request(
                    "open",
                    vec![
                        path.display().to_string(),
                        line.map(|n| n.to_string()).unwrap_or_default(),
                    ],
                ),
                Err(e) => return fail(&e),
            },
            _ => return stopped(first, Stop::Usage),
        },
        "run" => match run_args(&rest) {
            Ok(args) => request("run", args),
            Err(stop) => return stopped(first, stop),
        },
        "logs" => match logs_args(&rest) {
            Ok((args, None)) => request("logs", args),
            Ok((mut args, Some(wait))) => {
                args.push("one".into());
                return logs_until(&request("logs", args), &wait);
            }
            Err(stop) => return stopped(first, stop),
        },
        "check" if rest.is_empty() => return check_here(&request("check", Vec::new())),
        "check" => match rest.as_slice() {
            [flag, command @ ..] if flag == "--set" && !command.is_empty() => {
                request("check", vec![command.join(" ")])
            }
            _ => return stopped(first, Stop::Usage),
        },
        "page" => match page_args(&rest) {
            Ok(args) => request("page", args),
            Err(stop) => return stopped(first, stop),
        },
        "agent" if let Some(code) = crate::headless::cli(&rest, &cwd) => return Cli::Exit(code),
        "agent" => match agent_args(&rest) {
            Ok(AgentCmd::Send(mut args)) => {
                if args[0] == "new" && !args[2].is_empty() {
                    match resolve_dir(&cwd, &args[2]) {
                        Ok(dir) => args[2] = dir.display().to_string(),
                        Err(e) => return fail(&e),
                    }
                }
                if args[0] == "new" {
                    with_opener(&mut args, std::env::var(crate::agent::SESSION_VAR).ok());
                    let reports = args.get(OPENER_ARG + 1).is_some_and(|r| r == "report");
                    if reports && args[OPENER_ARG].is_empty() {
                        // l10n: an error printed in the terminal.
                        return fail(
                            "--report needs a session to report to: run it from an agent in arakun",
                        );
                    }
                }
                // The window says who stopped a session: the agent whose
                // shell ran this, when one did.
                if args[0] == "stop"
                    && let Some(by) = std::env::var(crate::agent::SESSION_VAR)
                        .ok()
                        .filter(|by| !by.trim().is_empty())
                {
                    args.push(by.trim().to_string());
                }
                request("agent", signed(args))
            }
            Ok(AgentCmd::Wait { ids, any, timeout }) => {
                return agent_wait(&cwd, &ids, any, timeout);
            }
            Ok(AgentCmd::Pending { json }) => {
                return agent_pending(&cwd, json);
            }
            Err(stop) => return stopped(first, stop),
        },
        #[cfg(feature = "coderlabs")]
        "voz" => return Cli::Exit(crate::island_host::voz(&rest)),
        #[cfg(feature = "coderlabs")]
        "reunion" | "reunión" => return Cli::Exit(crate::island_host::reunion(&rest)),
        "island" => match island_args(&rest) {
            Some(args) => return Cli::Exit(crate::island_host::cli(&args)),
            None => return stopped(first, Stop::Usage),
        },
        "rename" => match rest.as_slice() {
            [name] if !name.starts_with('-') => request("rename", vec![name.clone()]),
            _ => return stopped(first, Stop::Usage),
        },
        "feedback" => {
            match feedback_args(&rest, std::io::stdin(), std::env::var("ARAKUN_AGENT").ok()) {
                Ok(args) => request("feedback", args),
                Err(stop) => return stopped(first, stop),
            }
        }
        "notify" if !rest.is_empty() => request("notify", vec![rest.join(" ")]),
        "notify" => return stopped(first, Stop::Usage),
        "peer-review" if !rest.is_empty() => request("peer-review", vec![rest.join(" ")]),
        "peer-review" => return stopped(first, Stop::Usage),
        "ls" => match ls_args(&rest) {
            Ok(args) => request("ls", args),
            Err(stop) => return stopped(first, stop),
        },
        "action" => match action_args(&rest) {
            Ok(ActionCmd::Ls { json, words }) => return action_ls(&words, json),
            Ok(ActionCmd::Run { action, json }) => {
                let req = Request {
                    action: Some(action),
                    ..request("action", own_session().into_iter().collect())
                };
                return action_run(&req, json, send);
            }
            Err(stop) => {
                let cmd = match rest.first().map(String::as_str) {
                    Some(sub @ ("ls" | "run")) => format!("action {sub}"),
                    _ => "action".into(),
                };
                return stopped(&cmd, stop);
            }
        },
        "automation" => match automation::parse(&rest) {
            Ok(cmd) => {
                let req = request("automation", automation_args(&rest, own_session()));
                if let automation::Cmd::Run { wait, .. } = cmd {
                    return automation_run(&req, wait, send);
                }
                req
            }
            Err(wrong) => {
                let stop = match wrong {
                    automation::Wrong::Help => Stop::Help,
                    automation::Wrong::Flag(flag) => Stop::Flag(flag),
                    automation::Wrong::Usage => Stop::Usage,
                    automation::Wrong::Says(why) => Stop::Message(why),
                };
                let sub = rest.first().map(|sub| format!("automation {sub}"));
                let sub = sub.filter(|s| usage_of(s).is_some());
                return stopped(sub.as_deref().unwrap_or("automation"), stop);
            }
        },
        "marketplace" => match marketplace_args(&rest) {
            Ok(args) => request("marketplace", args),
            Err(stop) => {
                let cmd = match rest.first().map(String::as_str) {
                    Some("remove") => "marketplace remove",
                    _ => "marketplace",
                };
                return stopped(cmd, stop);
            }
        },
        "clean" => match crate::cleanup::cli::Asked::parse(&rest) {
            Ok(asked) => {
                let req = request("clean", asked.args());
                return answered(&req, send, |reply| clean_said(reply, &asked));
            }
            Err(stop) => return stopped(first, stop),
        },
        "show" if rest.is_empty() => request("show", Vec::new()),
        "show" => return usage("arakun show"),
        "quit" if rest.is_empty() => request("quit", Vec::new()),
        "quit" => return usage("arakun quit"),
        "restart" => match restart_args(&rest, std::process::id()) {
            Ok(args) => request("restart", args),
            Err(stop) => return stopped(first, stop),
        },
        "add" => match rest.as_slice() {
            [] => request("add", vec![cwd.display().to_string()]),
            [dir] => match resolve_dir(&cwd, dir) {
                Ok(dir) => request("add", vec![dir.display().to_string()]),
                Err(e) => return fail(&e),
            },
            _ => return stopped(first, Stop::Usage),
        },
        // `arakun .` like an editor.
        dir if args.len() == 1 && Path::new(dir).is_dir() => match resolve_dir(&cwd, dir) {
            Ok(dir) => request("add", vec![dir.display().to_string()]),
            Err(e) => return fail(&e),
        },
        dir if Path::new(dir).is_dir() => return usage("arakun <dir>"),
        // A typo must not start a second window on the same state.
        word => return unknown(word),
    };
    match send(&req) {
        Ok(reply) if reply.ok => {
            if !reply.message.is_empty() {
                println!("{}", reply.message);
            }
            Cli::Exit(0)
        }
        Ok(reply) => {
            fail(&reply.message);
            // A person kept it, or did not answer: 3, as `arakun action` does.
            Cli::Exit(reply.code.as_deref().map_or(1, crate::actions::exit_code))
        }
        Err(e) if crate::private_socket::nobody_listens(&e) => {
            if req.cmd == "add" {
                Cli::AppWith(PathBuf::from(&req.args[0]))
            } else {
                fail("arakun is not running")
            }
        }
        Err(e) => fail(&format!("could not reach arakun: {e}")),
    }
}

/// `arakun island`'s usage, for the island's own mistakes.
pub(crate) fn island_usage() -> String {
    usage_of("island").unwrap_or_default()
}

/// The island card's buttons, by the word that presses each.
pub(crate) const ISLAND_BUTTONS: &[&str] = &["view", "later", "approve", "deny"];

/// Other words that still press them: "open" was "view" for a while.
pub(crate) const ISLAND_BUTTONS_OLD: &[&str] = &["open"];

/// The Spanish words the buttons had first, which still press them.
pub(crate) const ISLAND_BUTTONS_ES: &[&str] = &["ver", "luego", "aprobar", "rechazar"];

/// `arakun island`'s state, or `alert` with its title and subtitle.
fn island_args(rest: &[String]) -> Option<Vec<String>> {
    match rest {
        [] => Some(Vec::new()),
        [state]
            if [
                "sleeping",
                "idle",
                "working",
                "speaking",
                "listening",
                "list",
                "auto",
                "show",
                "fps",
            ]
            .contains(&state.as_str())
                || ISLAND_BUTTONS.contains(&state.as_str())
                || ISLAND_BUTTONS_ES.contains(&state.as_str())
                || ISLAND_BUTTONS_OLD.contains(&state.as_str()) =>
        {
            Some(vec![state.clone()])
        }
        #[cfg(feature = "coderlabs")]
        [wake, state] if wake == "wake" && ["maybe", "yes", "no"].contains(&state.as_str()) => {
            Some(vec![wake.clone(), state.clone()])
        }
        [alert, title, subtitle @ ..] if alert == "alert" && subtitle.len() <= 1 => Some(
            [alert, title]
                .into_iter()
                .chain(subtitle)
                .cloned()
                .collect(),
        ),
        // `island_host::external` checks the rest.
        #[cfg(windows)]
        [first, ..] if first == "session" || first == "hook" => Some(rest.to_vec()),
        _ => None,
    }
}

/// Takes `-s`/`--side` out of a command's arguments. For `run`, `notify` and
/// `agent` only before the rest, which is a command line or a message of its own
/// (`arakun run du -s .`); elsewhere anywhere, as `arakun open file -s` reads.
fn side_flag(cmd: &str, args: &[String]) -> (bool, Vec<String>) {
    let is_flag = |a: &String| matches!(a.as_str(), "-s" | "--side");
    if matches!(
        cmd,
        "run" | "notify" | "agent" | "feedback" | "peer-review" | "action" | "automation"
    ) {
        let lead = args.iter().take_while(|a| is_flag(a)).count();
        return (lead > 0, args[lead..].to_vec());
    }
    let side = args.iter().any(is_flag);
    (side, args.iter().filter(|a| !is_flag(a)).cloned().collect())
}

/// `--kind <kind> <text…|->` as `[kind, text, agent]`. `-` reads the text from
/// `stdin`; `agent` is the `ARAKUN_AGENT` of the caller. The app checks again.
fn feedback_args(
    rest: &[String],
    stdin: impl std::io::Read,
    agent: Option<String>,
) -> Result<Vec<String>, Stop> {
    let max = crate::surveys::agent::MAX_CHARS;
    let (flag, rest) = rest.split_first().ok_or(Stop::Usage)?;
    if flag != "--kind" {
        // Help, or a flag it does not know, is not the payload.
        flags_end(flag)?;
        return Err(Stop::Usage);
    }
    let (kind, rest) = match rest.split_first() {
        Some((kind, rest)) if crate::surveys::ids::AGENT_KINDS.contains(&kind.as_str()) => {
            (kind, rest)
        }
        _ => return Err(Stop::Usage),
    };
    let rest = payload(rest)?;
    let text = match rest {
        [] => return Err(Stop::Usage),
        [dash] if dash == "-" => {
            let mut bytes = Vec::new();
            // A little past the limit is enough to know it is too long.
            let _ = stdin.take(4 * max as u64 + 4).read_to_end(&mut bytes);
            String::from_utf8_lossy(&bytes).into_owned()
        }
        words => words.join(" "),
    };
    let text = text.trim();
    if text.is_empty() {
        return Err(Stop::Usage);
    }
    if text.chars().count() > max {
        return Err(Stop::Message(format!(
            "the feedback is over {max} characters; shorten it"
        )));
    }
    let agent = crate::surveys::agent::clean_agent(&agent.unwrap_or_default());
    Ok(vec![kind.clone(), text.to_string(), agent])
}

/// Seconds `arakun run --ready/--port` waits unless told otherwise, and the most it may.
pub const RUN_WAIT: u64 = 60;
pub const MAX_RUN_WAIT: u64 = 600;

/// `[--ready text] [--port n] [--timeout secs] command…`, sent as `[command]`,
/// or `[command, text, port, secs]` when there is something to wait for.
/// Only flags before the command count, so `vite --port 3000` keeps its own.
fn run_args(rest: &[String]) -> Result<Vec<String>, Stop> {
    let (mut ready, mut port, mut timeout) = (String::new(), String::new(), String::new());
    let mut i = 0;
    while let Some(flag) = rest.get(i) {
        let slot = match flag.as_str() {
            "--ready" => &mut ready,
            "--port" => &mut port,
            "--timeout" => &mut timeout,
            _ => {
                i += flags_end(flag)?;
                break;
            }
        };
        *slot = rest
            .get(i + 1)
            .filter(|v| !v.is_empty())
            .ok_or(Stop::Usage)?
            .clone();
        i += 2;
    }
    let command = rest[i..].join(" ");
    if command.trim().is_empty() {
        return Err(Stop::Usage);
    }
    if !port.is_empty() && port.parse::<u16>().ok().filter(|p| *p > 0).is_none() {
        return Err(Stop::Usage);
    }
    if !timeout.is_empty()
        && timeout
            .parse::<u64>()
            .ok()
            .filter(|s| (1..=MAX_RUN_WAIT).contains(s))
            .is_none()
    {
        return Err(Stop::Usage);
    }
    match (ready.is_empty() && port.is_empty(), timeout.is_empty()) {
        (true, true) => Ok(vec![command]),
        (true, false) => Err(Stop::Usage),
        (false, _) => Ok(vec![command, ready, port, timeout]),
    }
}

/// How long the client waits for an answer: `arakun page` waits for loads and
/// clicks, each bounded on the app's side; `arakun run --ready` for its timeout.
fn reply_wait(req: &Request) -> Duration {
    if req.cmd == "peer-review" {
        return Duration::from_secs(16 * 60);
    }
    // An action may wait for a person's approval in the window, which gives
    // up after 5 minutes; the margin lets that answer arrive.
    // One from a session can be a run that asks first, as below.
    let session = |at: usize| req.args.get(at).is_some_and(|s| !s.is_empty());
    let asks = req.cmd == "action" && session(0);
    if matches!(req.cmd.as_str(), "action" | "marketplace") && !asks {
        return Duration::from_secs(5 * 60 + 15);
    }
    // It reads the size of every file, and deletes some gigabytes with --yes.
    if req.cmd == "clean" {
        return Duration::from_secs(60 * 60);
    }
    // An agent's change waits for a person to answer its card, and so does its
    // run of an automation that merges.
    let waits = |sub: &String| match sub.as_str() {
        "add" | "edit" | "remove" | "on" | "off" => true,
        "run" => session(1),
        _ => false,
    };
    if asks || req.cmd == "automation" && req.args.first().is_some_and(waits) {
        return crate::agent::AUTOMATION_WAIT + Duration::from_secs(15);
    }
    let run = (req.cmd == "run" && req.args.len() > 1).then(|| {
        req.args
            .get(3)
            .and_then(|s| s.parse().ok())
            .unwrap_or(RUN_WAIT)
            + 15
    });
    Duration::from_secs(run.unwrap_or(90).max(90))
}

/// Lines `arakun logs` prints unless told otherwise.
pub const LOG_LINES: usize = 200;

/// What `arakun logs --until` waits for in a terminal's new output.
#[derive(Debug, PartialEq)]
struct LogsWait {
    text: String,
    timeout: Duration,
}

/// `[-n lines] [terminal] [--until text [--timeout secs]]` in any order, sent
/// as `[lines, terminal]`; the wait stays with the client, which polls.
fn logs_args(rest: &[String]) -> Result<(Vec<String>, Option<LogsWait>), Stop> {
    let mut lines = LOG_LINES;
    let mut which: Option<&String> = None;
    let (mut until, mut timeout) = (None, None);
    let mut it = rest.iter();
    let bad = || Stop::Usage;
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "-n" | "--lines" => {
                lines = it
                    .next()
                    .and_then(|n| n.parse().ok())
                    .filter(|n| *n > 0)
                    .ok_or_else(bad)?
            }
            "--until" => until = Some(it.next().filter(|t| !t.is_empty()).ok_or_else(bad)?.clone()),
            "--timeout" => {
                timeout = Some(
                    it.next()
                        .and_then(|s| s.parse::<u64>().ok())
                        .filter(|s| (1..=MAX_RUN_WAIT).contains(s))
                        .ok_or_else(bad)?,
                )
            }
            // No payload: help or a flag it doesn't know counts anywhere.
            _ if flags_end(arg)? > 0 => return Err(bad()),
            _ if which.is_none() => which = Some(arg),
            _ => return Err(bad()),
        }
    }
    let wait = match (until, timeout) {
        (Some(text), secs) => Some(LogsWait {
            text,
            timeout: Duration::from_secs(secs.unwrap_or(RUN_WAIT)),
        }),
        (None, Some(_)) => return Err(bad()),
        (None, None) => None,
    };
    Ok((
        vec![lines.to_string(), which.cloned().unwrap_or_default()],
        wait,
    ))
}

/// What a terminal printed since `before` was read: what follows the last lines
/// of `before` in `now`. Scrollback may have dropped the start of `before`, so
/// the match is on a few lines; the newest of them may since have grown (a
/// prompt with a command typed after it), so it only has to start the same.
fn fresh_output<'a>(before: &str, now: &'a str) -> &'a str {
    let anchor: Vec<&str> = before
        .lines()
        .rev()
        .filter(|l| !l.trim().is_empty())
        .take(3)
        .collect();
    if anchor.is_empty() {
        return now;
    }
    let lines: Vec<(usize, &str)> = now
        .split_inclusive('\n')
        .scan(0, |at, l| {
            let start = *at;
            *at += l.len();
            Some((start, l))
        })
        .collect();
    let line = |i: usize| lines[i].1.trim_end_matches(['\n', '\r']);
    let non_empty: Vec<usize> = (0..lines.len())
        .filter(|&i| !line(i).trim().is_empty())
        .collect();
    // The anchor reads newest first; walk `now`'s non-empty lines the same way.
    // Fewer anchor lines are tried when the full set no longer fits on screen.
    for size in (1..=anchor.len()).rev() {
        for w in (size - 1..non_empty.len()).rev() {
            let same = |k: usize| {
                let (now, was) = (line(non_empty[w - k]).trim_end(), anchor[k].trim_end());
                if k == 0 {
                    now.starts_with(was)
                } else {
                    now == was
                }
            };
            if (0..size).all(same) {
                let end = lines[non_empty[w]];
                return &now[end.0 + end.1.len()..];
            }
        }
    }
    now
}

/// `arakun logs --until`: polls the terminal until new output shows the text,
/// then prints that output; fails when the time runs out or a command that
/// `arakun run` started exits first.
fn logs_until(req: &Request, wait: &LogsWait) -> Cli {
    let mut all = req.clone();
    all.args[0] = usize::MAX.to_string();
    let before = match ask(&all) {
        Ok(text) => text,
        Err(e) => return fail(&e),
    };
    let needle = wait.text.to_lowercase();
    let start = Instant::now();
    loop {
        std::thread::sleep(Duration::from_millis(250));
        let now = match ask(&all) {
            Ok(text) => text,
            Err(e) => return fail(&e),
        };
        let fresh = fresh_output(&before, &now);
        let lines: usize = req.args[0].parse().unwrap_or(LOG_LINES);
        let shown = || {
            let all: Vec<&str> = fresh.trim_end().lines().collect();
            all[all.len().saturating_sub(lines)..].join("\n")
        };
        if fresh.to_lowercase().contains(&needle) {
            println!("{}", shown());
            return Cli::Exit(0);
        }
        let exited = fresh.lines().rev().find_map(|l| {
            l.strip_prefix("[exit ")?
                .strip_suffix(']')?
                .parse::<i32>()
                .ok()
        });
        if let Some(code) = exited {
            eprintln!("{}", shown());
            return fail(&format!(
                "the command exited with code {code} before its output showed \"{}\"",
                wait.text
            ));
        }
        if start.elapsed() >= wait.timeout {
            eprintln!("{}", shown());
            return fail(&format!(
                "no new output showed \"{}\" within {} s",
                wait.text,
                wait.timeout.as_secs()
            ));
        }
    }
}

/// What arakun answered, or why there is no answer.
fn ask(req: &Request) -> Result<String, String> {
    match send(req) {
        Ok(reply) if reply.ok => Ok(reply.message),
        Ok(reply) => Err(reply.message),
        Err(e) if crate::private_socket::nobody_listens(&e) => Err("arakun is not running".into()),
        Err(e) => Err(format!("could not reach arakun: {e}")),
    }
}

/// Entries `arakun agent log` prints, and seconds `arakun agent wait` waits,
/// unless told otherwise.
pub const AGENT_LOG: usize = 30;

/// What `arakun agent status` says of a start that waits in the queue, and
/// how the reply to a start that was queued begins.
// l10n: a reply to `arakun agent`, printed in the terminal.
pub const QUEUED: &str = "queued";
pub const AGENT_WAIT: u64 = 3600;

#[derive(Debug, PartialEq)]
enum AgentCmd {
    /// Sent as `[subcommand, args…]`.
    Send(Vec<String>),
    /// Stays with the client, which polls one or more sessions' status.
    Wait {
        ids: Vec<String>,
        any: bool,
        timeout: Duration,
    },
    /// Combines headless pending requests with any running window's pending permissions.
    Pending { json: bool },
}

/// An `agent` request's arguments as this process sends them: with the token
/// Arakun gave a sandboxed session's agent, which tells the window who asks.
fn signed(args: Vec<String>) -> Vec<String> {
    let token = std::env::var(crate::agent::caller::VAR).ok();
    crate::agent::caller::signed(args, token)
}

/// Adds to `agent new`'s arguments the session the command runs in, from
/// the agent's `ARAKUN_SESSION`, so the window keeps it as the new session's
/// opener. It goes after the optional `worktree` and `after` slots, before `report`, `lean`
/// and `captain`.
fn with_opener(args: &mut Vec<String>, opener: Option<String>) {
    let Some(opener) = opener.filter(|o| !o.trim().is_empty()) else {
        return;
    };
    if args.len() <= OPENER_ARG {
        args.resize(OPENER_ARG + 1, String::new());
    }
    args[OPENER_ARG] = opener.trim().to_string();
}

/// Where `agent new`'s arguments name the opener; `report`, `lean` and `captain` follow it.
pub const OPENER_ARG: usize = 10;

/// `arakun agent …`. `new [--model m] [--effort e] [--dir d] [--title t] [--ask] prompt…`
/// is sent as `[new, model, dir, title, "ask" or "", prompt, effort]`, its flags only
/// before the prompt; `log [-n N] id` as `[log, id, N]`; the others as typed.
fn agent_args(rest: &[String]) -> Result<AgentCmd, Stop> {
    let bad = || Stop::Usage;
    let (sub, rest) = rest.split_first().ok_or_else(bad)?;
    let args = match (sub.as_str(), rest) {
        ("new", _) => {
            let (mut model, mut dir, mut title, mut ask) =
                (String::new(), String::new(), String::new(), false);
            let (mut effort, mut mode, mut worktree, mut after) =
                (String::new(), String::new(), false, String::new());
            let (mut report, mut lean, mut captain) = (false, false, false);
            let mut i = 0;
            while let Some(flag) = rest.get(i) {
                let slot = match flag.as_str() {
                    "--model" => &mut model,
                    "--effort" => &mut effort,
                    "--dir" => &mut dir,
                    "--title" => &mut title,
                    "--mode" => &mut mode,
                    "--after" => &mut after,
                    "--ask" => {
                        ask = true;
                        i += 1;
                        continue;
                    }
                    "--report" => {
                        report = true;
                        i += 1;
                        continue;
                    }
                    "--lean" => {
                        lean = true;
                        i += 1;
                        continue;
                    }
                    "--captain" => {
                        captain = true;
                        i += 1;
                        continue;
                    }
                    "--worktree" => {
                        worktree = true;
                        i += 1;
                        continue;
                    }
                    _ => {
                        i += flags_end(flag)?;
                        break;
                    }
                };
                *slot = rest
                    .get(i + 1)
                    .filter(|v| !v.is_empty())
                    .ok_or_else(bad)?
                    .clone();
                i += 2;
            }
            let prompt = rest[i..].join(" ");
            if prompt.trim().is_empty() {
                return Err(bad());
            }
            let ask = if ask {
                "ask".to_string()
            } else {
                String::new()
            };
            let mut args = vec!["new".into(), model, dir, title, ask, prompt, effort, mode];
            if worktree || !after.is_empty() {
                args.push(if worktree {
                    "worktree".into()
                } else {
                    String::new()
                });
            }
            if !after.is_empty() {
                args.push(after);
            }
            if report {
                args.resize(OPENER_ARG + 1, String::new());
                args.push("report".into());
            }
            if lean {
                args.resize(OPENER_ARG + 2, String::new());
                args.push("lean".into());
            }
            if captain {
                args.resize(OPENER_ARG + 3, String::new());
                args.push("captain".into());
            }
            args
        }
        ("log", _) => {
            let (mut id, mut lines) = (None, AGENT_LOG);
            let mut it = rest.iter();
            while let Some(arg) = it.next() {
                match arg.as_str() {
                    "-n" | "--lines" => {
                        lines = it
                            .next()
                            .and_then(|n| n.parse().ok())
                            .filter(|n| *n > 0)
                            .ok_or_else(bad)?
                    }
                    _ if is_help(arg) => return Err(Stop::Help),
                    _ if id.is_none() && !arg.starts_with('-') => id = Some(arg.clone()),
                    _ => return Err(bad()),
                }
            }
            let id = id.ok_or_else(bad)?;
            vec!["log".into(), id, lines.to_string()]
        }
        ("wait", _) => {
            let (mut ids, mut any, mut secs) = (Vec::new(), false, AGENT_WAIT);
            let mut it = rest.iter();
            while let Some(arg) = it.next() {
                match arg.as_str() {
                    "--any" => any = true,
                    "--timeout" => {
                        secs = it
                            .next()
                            .and_then(|s| s.parse().ok())
                            .filter(|s| *s > 0)
                            .ok_or_else(bad)?
                    }
                    _ if is_help(arg) => return Err(Stop::Help),
                    _ if !arg.starts_with('-') => {
                        if !ids.contains(arg) {
                            ids.push(arg.clone());
                        }
                    }
                    _ => return Err(bad()),
                }
            }
            if ids.is_empty() {
                return Err(bad());
            }
            return Ok(AgentCmd::Wait {
                ids,
                any,
                timeout: Duration::from_secs(secs),
            });
        }
        ("ls", _) => {
            let (mut all, mut working, mut limit) = (false, false, None::<usize>);
            let mut it = rest.iter();
            while let Some(arg) = it.next() {
                match arg.as_str() {
                    "--all" => all = true,
                    "--working" => working = true,
                    "-n" | "--limit" => {
                        limit = Some(
                            it.next()
                                .and_then(|n| n.parse().ok())
                                .filter(|n| *n > 0)
                                .ok_or_else(bad)?,
                        );
                    }
                    _ if is_help(arg) => return Err(Stop::Help),
                    _ => return Err(bad()),
                }
            }
            let mut out = vec!["ls".into()];
            if all {
                out.push("all".into());
            }
            if working {
                out.push("working".into());
            }
            if let Some(n) = limit {
                out.push(format!("limit={n}"));
            }
            out
        }
        ("status", [id]) if !id.starts_with('-') => vec!["status".into(), id.clone()],
        ("pending", []) => return Ok(AgentCmd::Pending { json: false }),
        ("pending", [j]) if j == "--json" => return Ok(AgentCmd::Pending { json: true }),
        ("approve" | "deny", _) => {
            let (id, req_id, note) = decision_args(rest, sub == "deny").ok_or_else(bad)?;
            if sub == "deny" {
                vec!["deny".into(), id, req_id, note]
            } else {
                vec!["approve".into(), id, req_id]
            }
        }
        ("send", [id, text @ ..]) if !text.join(" ").trim().is_empty() => {
            vec!["send".into(), id.clone(), text.join(" ")]
        }
        ("stop", [id]) => vec!["stop".into(), id.clone()],
        _ => return Err(bad()),
    };
    Ok(AgentCmd::Send(args))
}

/// `<id> [req_id] [-m|--reason <text>]` of `agent deny`, and `<id> [req_id]` of
/// `agent approve`, as `(id, req_id, reason)`; `None` is a usage error. A reason
/// is given with the flag, so one word never passes for the req_id; words after
/// the req_id still join it. `req_id` is empty when left out.
pub(crate) fn decision_args(rest: &[String], deny: bool) -> Option<(String, String, String)> {
    let mut positional: Vec<&String> = Vec::new();
    let mut words: Vec<&str> = Vec::new();
    let mut it = rest.iter();
    while let Some(arg) = it.next() {
        if positional.len() >= 2 {
            words.push(arg);
            continue;
        }
        match arg.as_str() {
            "-m" | "--reason" if deny => words.push(it.next().filter(|r| !r.is_empty())?),
            _ if arg.starts_with('-') => return None,
            _ => positional.push(arg),
        }
    }
    if !deny && !words.is_empty() {
        return None;
    }
    let [id, req_id @ ..] = &positional[..] else {
        return None;
    };
    let req_id = req_id.first().map_or_else(String::new, |r| r.to_string());
    Some((id.to_string(), req_id, words.join(" ")))
}

/// Where `arakun agent start` starts its agent.
#[derive(Debug, PartialEq)]
enum Start {
    /// The arguments of `agent new` (in the window) or `agent run` (headless),
    /// the subcommand first.
    Here(Vec<String>),
    /// The arguments of `server new`, for the server running on this machine.
    Server(Vec<String>),
}

/// The flags of `agent new`, `agent run` and `server new`: which take a value,
/// and which of the three take each.
const START_FLAGS: &[(&str, bool, [bool; 3])] = &[
    // (flag, takes a value, [window, headless, server])
    ("--model", true, [true, true, true]),
    ("--effort", true, [true, true, true]),
    ("--dir", true, [true, true, true]),
    ("--worktree", false, [true, false, false]),
    ("--after", true, [true, false, false]),
    ("--report", false, [true, false, false]),
    ("--lean", false, [true, false, false]),
    ("--captain", false, [true, false, false]),
    ("--cwd", true, [false, true, true]),
    ("--title", true, [true, true, true]),
    ("--mode", true, [true, false, false]),
    ("--ask", false, [true, false, false]),
    ("--resume", true, [false, true, false]),
    ("--policy", true, [false, true, false]),
    ("--allow", true, [false, true, false]),
    ("--read", true, [false, true, false]),
    ("--append-system-prompt", true, [false, true, false]),
    ("--timeout", true, [false, true, false]),
    ("--result", true, [false, true, false]),
    ("--no-sandbox", false, [false, true, false]),
    ("--yes", false, [false, true, false]),
    ("--wait", false, [false, true, false]),
];

/// The agents the window starts, by the prefix `agent new --model` gives them.
/// OpenCode takes its `provider/model` as it is.
const WINDOW_AGENTS: &str = "claude, opencode or workers-ai";

/// `arakun agent start [--agent <a>] [--headless | --server] [flags…] <prompt…>`
/// as the command it is: `--agent` becomes the model's prefix for the window
/// and for headless runs, and goes to the server as it is.
fn start_args(rest: &[String]) -> Result<Start, Stop> {
    let value = |i: usize| -> Result<String, Stop> {
        rest.get(i)
            .filter(|v| !v.is_empty())
            .cloned()
            .ok_or(Stop::Usage)
    };
    let (mut agent, mut headless, mut server) = (String::new(), false, false);
    let mut flags: Vec<(String, Option<String>)> = Vec::new();
    let mut i = 0;
    while let Some(arg) = rest.get(i) {
        match arg.as_str() {
            "--agent" => {
                agent = value(i + 1)?;
                i += 2;
            }
            "--headless" => {
                headless = true;
                i += 1;
            }
            "--server" => {
                server = true;
                i += 1;
            }
            _ => match START_FLAGS.iter().find(|(f, ..)| f == arg) {
                Some((_, true, _)) => {
                    flags.push((arg.clone(), Some(value(i + 1)?)));
                    i += 2;
                }
                Some((_, false, _)) => {
                    flags.push((arg.clone(), None));
                    i += 1;
                }
                None => break,
            },
        }
    }
    // The prompt, with the `--` that lets it start with a dash.
    let skip = match rest.get(i) {
        Some(arg) => flags_end(arg)?,
        None => return Err(Stop::Usage),
    };
    let prompt = &rest[i + skip..];
    if prompt.join(" ").trim().is_empty() {
        return Err(Stop::Usage);
    }
    let (place, name) = match (headless, server) {
        (true, true) => {
            return Err(Stop::Message(
                "agent start: --headless or --server, not both".into(),
            ));
        }
        (true, false) => (1, "--headless"),
        (false, true) => (2, "--server"),
        (false, false) => (0, "the window"),
    };
    for (flag, _) in &flags {
        let takes = START_FLAGS.iter().any(|(f, _, on)| f == flag && on[place]);
        if !takes {
            return Err(Stop::Message(format!(
                "agent start: {flag} does not go with {name}"
            )));
        }
    }
    let workers_ai = crate::agent::workers_ai::CLI_PREFIX;
    let at = flags.iter().position(|(f, _)| f == "--model");
    let given = at.and_then(|i| flags[i].1.clone()).unwrap_or_default();
    let prefixed = |prefix: &str| {
        if given.starts_with(prefix) {
            given.clone()
        } else {
            format!("{prefix}{given}")
        }
    };
    let model = match (place, agent.as_str()) {
        (2, _) | (_, "") => None,
        (_, "workers-ai") if given.is_empty() => Some(format!(
            "{workers_ai}{}",
            crate::agent::workers_ai::MODELS[0].id
        )),
        (_, "workers-ai") => Some(prefixed(workers_ai)),
        (1, other) => {
            return Err(Stop::Message(format!(
                "agent start: --headless runs workers-ai agents, not {other}"
            )));
        }
        // `claude/` alone: the app starts Claude Code on its default model.
        (_, "claude") => Some(prefixed("claude/")),
        (_, "opencode") if given.starts_with("claude/") || given.starts_with(workers_ai) => {
            return Err(Stop::Message(format!(
                "agent start: --model {given} is not an OpenCode model"
            )));
        }
        (_, "opencode") => None,
        (_, other) => {
            return Err(Stop::Message(format!(
                "agent start: the window starts {WINDOW_AGENTS}, not {other}; \
                 --server starts it on the Arakun server running here"
            )));
        }
    };
    match (model, at) {
        (Some(m), Some(i)) => flags[i].1 = Some(m),
        (Some(m), None) => flags.push(("--model".into(), Some(m))),
        (None, _) => {}
    }
    let mut out = vec![
        match place {
            1 => "run",
            _ => "new",
        }
        .to_string(),
    ];
    if place == 2 && !agent.is_empty() {
        out.extend(["--agent".to_string(), agent]);
    }
    for (flag, v) in flags {
        out.push(flag);
        out.extend(v);
    }
    // The server's parser has no `--`: everything after its flags is the prompt.
    if skip == 1 && place != 2 {
        out.push("--".into());
    }
    out.extend(prompt.iter().cloned());
    Ok(if place == 2 {
        Start::Server(out)
    } else {
        Start::Here(out)
    })
}

/// `arakun agent wait`: polls one or more sessions until they stop working,
/// then prints their status and last message; `--any` returns as soon as the
/// first stops. Headless sessions are read from disk, so they need no window;
/// the others are asked of it. Fails when a session ended in an error or the
/// time runs out.
fn agent_wait(cwd: &Path, ids: &[String], any: bool, timeout: Duration) -> Cli {
    let start = Instant::now();
    let multi = ids.len() > 1;
    let mut pending: Vec<String> = ids.to_vec();
    let mut had_error = false;
    loop {
        let mut still = Vec::with_capacity(pending.len());
        for id in pending {
            let (status, last) = match crate::headless::poll(&id) {
                Ok(Some(p)) => (
                    if p.working { "working" } else { p.status }.to_string(),
                    p.detail,
                ),
                Err(e) => return fail(&e),
                // Not a headless session: the window knows it, or nobody does.
                Ok(None) => {
                    let req = Request {
                        cwd: cwd.to_path_buf(),
                        cmd: "agent".into(),
                        args: signed(vec!["status".into(), id.clone()]),
                        side: false,
                        action: None,
                        sandboxed: false,
                        held: Vec::new(),
                    };
                    match ask(&req) {
                        Ok(text) => {
                            let (s, l) = text.split_once('\n').unwrap_or((&text, ""));
                            (s.to_string(), l.to_string())
                        }
                        Err(e) => return fail(&e),
                    }
                }
            };
            let (status, last) = (status.as_str(), last.as_str());
            // A queued start is waited for like the session it becomes.
            if status == "working" || status == QUEUED {
                still.push(id);
                continue;
            }
            if multi {
                println!("{id}  {status}");
            } else {
                println!("{status}");
            }
            if !last.trim().is_empty() {
                println!("{last}");
            }
            let errored = status == "error";
            had_error |= errored;
            if any || !multi {
                return Cli::Exit(if errored { 1 } else { 0 });
            }
        }
        if still.is_empty() {
            return Cli::Exit(if had_error { 1 } else { 0 });
        }
        pending = still;
        if start.elapsed() >= timeout {
            return if multi {
                fail(&format!(
                    "still working after {} s: {}",
                    timeout.as_secs(),
                    pending.join(", ")
                ))
            } else {
                fail(&format!(
                    "the session is still working after {} s",
                    timeout.as_secs()
                ))
            };
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// `arakun agent pending [--json]`: lists pending tool approvals from headless
/// sessions and (when Arakun is running) from window sessions.
fn agent_pending(cwd: &Path, json: bool) -> Cli {
    let req = Request {
        cwd: cwd.to_path_buf(),
        cmd: "agent".into(),
        args: if json {
            vec!["pending".into(), "json".into()]
        } else {
            vec!["pending".into()]
        },
        side: false,
        action: None,
        sandboxed: false,
        held: Vec::new(),
    };
    let window_reply = send(&req)
        .ok()
        .filter(|r| r.ok)
        .map(|r| r.message)
        .unwrap_or_default();
    if json {
        let items = pending_json(crate::headless::pending_all(), &window_reply);
        println!(
            "{}",
            serde_json::to_string_pretty(&items).unwrap_or_default()
        );
        return Cli::Exit(0);
    }
    let mut blocks = crate::headless::pending_text_lines();
    if !window_reply.trim().is_empty() {
        blocks.push(window_reply.trim_end().to_string());
    }
    if blocks.is_empty() {
        println!("nothing is waiting for you");
    } else {
        println!("{}", blocks.join("\n"));
    }
    Cli::Exit(0)
}

/// A call a window session waits on you for, in `arakun agent pending --json`.
pub(crate) fn pending_item(
    session: &str,
    req_id: &str,
    title: &str,
    summary: &str,
    cwd: &str,
) -> serde_json::Value {
    serde_json::json!({
        "session": session,
        "req_id": req_id,
        "source": "window",
        "title": title,
        "summary": summary,
        "cwd": cwd,
    })
}

/// The calls of headless sessions, then those of the window as it answered.
fn pending_json(headless: Vec<crate::headless::Pending>, window: &str) -> Vec<serde_json::Value> {
    let mut items: Vec<serde_json::Value> = headless
        .into_iter()
        .filter_map(|p| serde_json::to_value(p).ok())
        .collect();
    if let Ok(serde_json::Value::Array(win)) = serde_json::from_str(window) {
        items.extend(win);
    }
    items
}

/// `[-t N] [command args…]`, sent as `[N or "", command, args…]`; the app checks the rest.
fn page_args(rest: &[String]) -> Result<Vec<String>, Stop> {
    let is_flag = |a: &String| a == "-t" || a == "--tab";
    let (tab, rest) = match rest {
        [flag, n, rest @ ..] if is_flag(flag) => (
            n.parse::<usize>()
                .ok()
                .filter(|n| *n > 0)
                .ok_or(Stop::Usage)?
                .to_string(),
            rest,
        ),
        [flag] if is_flag(flag) => return Err(Stop::Usage),
        _ => (String::new(), rest),
    };
    let rest = payload(rest)?;
    Ok(std::iter::once(tab).chain(rest.iter().cloned()).collect())
}

/// `arakun check`: asks arakun for the project's check and runs it in this
/// process, at the environment's root, the way arakun runs it after a turn.
fn check_here(req: &Request) -> Cli {
    let reply = match send(req) {
        Ok(reply) => reply,
        Err(e) if crate::private_socket::nobody_listens(&e) => {
            return fail("arakun is not running");
        }
        Err(e) => return fail(&format!("could not reach arakun: {e}")),
    };
    let Some((dir, command)) = reply.message.split_once('\n').filter(|_| reply.ok) else {
        return fail(&reply.message);
    };
    eprintln!("$ {command}");
    let mut cmd = crate::platform::shell_command(command);
    cmd.current_dir(dir).env("CI", "1");
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        let err = cmd.exec();
        fail(&format!("could not run sh: {err}"))
    }
    #[cfg(windows)]
    match cmd.status() {
        Ok(status) => Cli::Exit(status.code().unwrap_or(1)),
        Err(e) => fail(&format!("could not run cmd.exe: {e}")),
    }
}

/// `flag` followed by `rest`, as a request's arguments.
#[cfg(any(feature = "coderlabs", feature = "canvas"))]
fn args_with(flag: &str, rest: &[String]) -> Vec<String> {
    std::iter::once(flag.to_string())
        .chain(rest.iter().cloned())
        .collect()
}

fn usage(line: &str) -> Cli {
    eprintln!("usage: {line}");
    Cli::Exit(2)
}

fn fail(message: &str) -> Cli {
    eprintln!("arakun: {message}");
    Cli::Exit(1)
}

/// The usage of a command, for `--help` and mistakes.
fn usage_of(cmd: &str) -> Option<String> {
    crate::cli::usage(cmd)
}

/// Commands whose arguments are only a payload, without flags of their own.
const NO_FLAGS: &[&str] = &[
    "browse",
    "palette",
    "open",
    "island",
    "rename",
    "notify",
    "peer-review",
    "add",
];

/// `restart [--now]` as `[now|wait, pid]`: the pid of the process that asks,
/// so the app can tell its own session's turn from the others'.
fn restart_args(rest: &[String], pid: u32) -> Result<Vec<String>, Stop> {
    let when = match rest {
        [] => "wait",
        [now] if now == "--now" => "now",
        [h, ..] if is_help(h) => return Err(Stop::Help),
        _ => return Err(Stop::Usage),
    };
    Ok(vec![when.into(), pid.to_string()])
}

/// What `arakun marketplace remove` removes.
pub(crate) const MARKETPLACE_KINDS: &[&str] = &["plugin", "skill", "widget", "server"];

/// `remove <kind> <name> [--scope <scope>]` as `[remove, kind, name, scope]`,
/// the scope empty when not given.
fn marketplace_args(rest: &[String]) -> Result<Vec<String>, Stop> {
    let Some((sub, rest)) = rest.split_first() else {
        return Err(Stop::Usage);
    };
    if is_help(sub) || rest.iter().any(|a| is_help(a)) {
        return Err(Stop::Help);
    }
    if sub != "remove" {
        return Err(Stop::Usage);
    }
    let (mut words, mut scope) = (Vec::new(), String::new());
    let mut it = rest.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--scope" => {
                scope = it
                    .next()
                    .filter(|s| matches!(s.as_str(), "user" | "project" | "local"))
                    .ok_or(Stop::Usage)?
                    .clone()
            }
            flag if flag.starts_with('-') => return Err(Stop::Flag(flag.into())),
            word => words.push(word.to_string()),
        }
    }
    match words.as_slice() {
        [kind, name] if MARKETPLACE_KINDS.contains(&kind.as_str()) => {
            Ok(vec!["remove".into(), kind.clone(), name.clone(), scope])
        }
        [kind, _] => Err(Stop::Message(format!(
            // l10n: CLI reply to `arakun marketplace`, printed in a terminal.
            "no kind `{kind}`: say plugin, skill, widget or server"
        ))),
        _ => Err(Stop::Usage),
    }
}

/// `arakun ls [--json]`: what the window is asked for.
fn ls_args(rest: &[String]) -> Result<Vec<String>, Stop> {
    match rest {
        [] => Ok(Vec::new()),
        [flag] if flag == "--json" => Ok(vec!["json".into()]),
        [flag, ..] if flag == "--json" => Err(Stop::Usage),
        [first, ..] => {
            flags_end(first)?;
            Err(Stop::Usage)
        }
    }
}

/// What `arakun action` was asked.
#[derive(Debug, PartialEq)]
enum ActionCmd {
    /// The list, only the actions that have every word in their name or
    /// description.
    Ls {
        json: bool,
        words: Vec<String>,
    },
    Run {
        action: ActionRequest,
        json: bool,
    },
}

/// `ls [--json] [words…]` or `run <name> [--env <env>] [--<arg> <value>]…
/// [--json]`. A name or an argument the list doesn't have stops here, before
/// the window; whether the values name anything is the window's to say.
fn action_args(rest: &[String]) -> Result<ActionCmd, Stop> {
    let (sub, rest) = rest.split_first().ok_or(Stop::Usage)?;
    match sub.as_str() {
        "ls" => {
            let (mut json, mut words) = (false, Vec::new());
            for arg in rest {
                if arg == "--json" {
                    json = true;
                } else if flags_end(arg)? == 0 {
                    words.push(arg.to_lowercase());
                }
            }
            Ok(ActionCmd::Ls { json, words })
        }
        "run" => {
            let (name, rest) = rest.split_first().ok_or(Stop::Usage)?;
            if flags_end(name)? != 0 {
                return Err(Stop::Usage);
            }
            let Some(def) = crate::actions::find(name) else {
                let unknown = crate::actions::Refusal::UnknownAction {
                    name: name.clone(),
                    suggest: crate::actions::closest(name),
                };
                return Err(Stop::Message(unknown.to_string()));
            };
            let mut action = ActionRequest {
                name: name.clone(),
                args: Vec::new(),
                env: None,
            };
            let mut json = false;
            let mut i = 0;
            while let Some(flag) = rest.get(i) {
                if flag == "--json" {
                    json = true;
                    i += 1;
                    continue;
                }
                if is_help(flag) {
                    return Err(Stop::Help);
                }
                let arg = flag
                    .strip_prefix("--")
                    .filter(|a| !a.is_empty())
                    .ok_or(Stop::Usage)?;
                let value = rest.get(i + 1).ok_or(Stop::Usage)?.clone();
                // An action that takes an environment as its argument, such
                // as select-env, gets `--env` as that.
                if def.args.iter().any(|a| a.name == arg) {
                    action.args.push((arg.to_string(), value));
                } else if arg == "env" {
                    action.env = Some(value);
                } else {
                    return Err(Stop::Message(format!(
                        "{} takes no --{arg}; arakun action ls {} says what it takes",
                        def.name, def.name
                    )));
                }
                i += 2;
            }
            Ok(ActionCmd::Run { action, json })
        }
        _ => {
            flags_end(sub)?;
            Err(Stop::Usage)
        }
    }
}

/// The actions that have every word of `words` in their name or English
/// description. The list is built in, so no window is asked.
fn actions_matching(words: &[String]) -> Vec<&'static crate::actions::Def> {
    crate::actions::ACTIONS
        .iter()
        .filter(|d| {
            let about = d.about.english().to_lowercase();
            words
                .iter()
                .all(|w| d.name.contains(w.as_str()) || about.contains(w.as_str()))
        })
        .collect()
}

/// `arakun action ls`: one line per action, or a JSON array with stable,
/// untranslated keys for agents.
fn action_list(words: &[String], json: bool) -> String {
    let defs = actions_matching(words);
    // The docs and agents read the same words whatever the interface language.
    let about = |d: &crate::actions::Def| {
        let about = d.about.english();
        about.trim_end_matches('.').to_string()
    };
    if json {
        let list: Vec<serde_json::Value> = defs
            .iter()
            .map(|d| {
                let mut entry = serde_json::json!({
                    "name": d.name,
                    "about": about(d),
                    "args": d.args.iter().map(|a| serde_json::json!({
                        "name": a.name,
                        "kind": a.kind.id(),
                        "required": a.required,
                    })).collect::<Vec<_>>(),
                    "class": d.class.id(),
                    "scope": d.scope.id(),
                });
                if d.mac_only {
                    entry["mac_only"] = true.into();
                }
                entry
            })
            .collect();
        return format!(
            "{}\n",
            serde_json::to_string_pretty(&list).unwrap_or_default()
        );
    }
    let usage = |d: &crate::actions::Def| {
        let mut out = d.name.to_string();
        for a in d.args {
            let value = match a.kind {
                crate::actions::ArgKind::Number { min, max } if max != u32::MAX => {
                    format!("{min}-{max}")
                }
                kind => kind.id().to_string(),
            };
            let arg = format!("--{} <{value}>", a.name);
            out.push(' ');
            out.push_str(&if a.required { arg } else { format!("[{arg}]") });
        }
        out
    };
    let usages: Vec<String> = defs.iter().map(|d| usage(d)).collect();
    // Long usages take their own width rather than push every line out.
    let width = usages
        .iter()
        .map(|u| u.chars().count())
        .max()
        .unwrap_or(0)
        .min(30);
    defs.iter()
        .zip(&usages)
        .map(|(d, u)| {
            let mac = if d.mac_only { " (macOS)" } else { "" };
            format!("{u:<width$}  {}{mac} ({})\n", about(d), d.class.id())
        })
        .collect()
}

fn action_ls(words: &[String], json: bool) -> Cli {
    let list = action_list(words, json);
    if list.is_empty() {
        return fail(&format!("no action has {}", words.join(" ")));
    }
    print!("{list}");
    Cli::Exit(0)
}

/// What `arakun action run` prints and exits with.
#[derive(Debug, PartialEq)]
struct Said {
    out: String,
    err: String,
    exit: i32,
}

/// What the window answers an `action` it doesn't know: it is older than
/// `arakun action`.
const OLD_WINDOW: &str = "unknown command `action`";

/// `arakun action run`'s output for the window's `reply` to `asked`: its one
/// line, or the refusal on stderr with an exit code by its code; with `json`,
/// an object for scripts, its keys and codes never translated.
fn action_said(reply: &Reply, asked: &ActionRequest, json: bool) -> Said {
    let old = !reply.ok && reply.code.is_none() && reply.message.starts_with(OLD_WINDOW);
    let message = if old {
        "the running Arakun is older than this arakun command and has no actions; \
         run arakun restart to start the new one"
            .to_string()
    } else {
        reply.message.clone()
    };
    let exit = match &reply.code {
        _ if reply.ok => 0,
        Some(code) => crate::actions::exit_code(code),
        None => 1,
    };
    if json {
        let data = reply.data.as_deref();
        let field = |key: &str| data.and_then(|d| d.get(key)).cloned();
        let mut out = serde_json::json!({
            "ok": reply.ok,
            "action": field("action").unwrap_or_else(|| asked.name.clone().into()),
            "env": field("env").unwrap_or_else(|| asked.env.clone().into()),
            "message": message,
        });
        if let Some(code) = &reply.code {
            out["code"] = code.clone().into();
        }
        if let Some(result) = field("result") {
            out["result"] = result;
        }
        return Said {
            out: format!("{out}\n"),
            err: String::new(),
            exit,
        };
    }
    let (out, err) = match reply.ok {
        true if message.is_empty() => (String::new(), String::new()),
        true => (format!("{message}\n"), String::new()),
        false => (String::new(), format!("arakun: {message}\n")),
    };
    Said { out, err, exit }
}

/// Sends `req`, an `action` request, and prints the answer.
fn action_run(req: &Request, json: bool, send: Sender) -> Cli {
    let Some(asked) = &req.action else {
        return Cli::Exit(2);
    };
    answered(req, send, |reply| action_said(reply, asked, json))
}

/// `arakun clean`'s output for the window's `reply`: its answer as text or,
/// with `--json`, as it came; else why there is none.
fn clean_said(reply: &Reply, asked: &crate::cleanup::cli::Asked) -> Said {
    let Some(data) = reply.data.as_deref().filter(|_| reply.ok) else {
        return Said {
            out: String::new(),
            err: format!("arakun: {}\n", reply.message),
            exit: 1,
        };
    };
    match serde_json::from_value::<crate::cleanup::cli::Answer>(data.clone()) {
        Ok(answer) => Said {
            out: if asked.json {
                format!("{data:#}\n")
            } else {
                answer.text(asked)
            },
            err: String::new(),
            exit: answer.failed(asked).into(),
        },
        Err(e) => Said {
            out: String::new(),
            err: format!("arakun: could not read the answer: {e}\n"),
            exit: 1,
        },
    }
}

/// Sends `req` and prints what `say` makes of the answer.
fn answered(req: &Request, send: Sender, say: impl Fn(&Reply) -> Said) -> Cli {
    match send(req) {
        Ok(reply) => {
            let said = say(&reply);
            print!("{}", said.out);
            eprint!("{}", said.err);
            Cli::Exit(said.exit)
        }
        Err(e) if crate::private_socket::nobody_listens(&e) => fail("arakun is not running"),
        Err(e) => fail(&format!("could not reach arakun: {e}")),
    }
}

/// The session whose agent runs this command; None in a person's terminal.
fn own_session() -> Option<String> {
    let id = std::env::var(crate::agent::SESSION_VAR).ok()?;
    Some(id.trim().to_string()).filter(|id| !id.is_empty())
}

/// `arakun automation`'s words as they are sent: the subcommand, the session
/// whose agent ran it or nothing, and the rest as typed.
fn automation_args(rest: &[String], session: Option<String>) -> Vec<String> {
    let mut args = rest.to_vec();
    args.insert(1, session.unwrap_or_default().trim().to_string());
    args
}

/// How often `arakun automation run --wait` asks how the run stands.
const RUN_POLL: Duration = Duration::from_millis(500);

/// `arakun automation run`: starts it, and with `wait` stays until it ended.
/// What it waits on goes to stderr, so stdout has the outcome alone.
fn automation_run(req: &Request, wait: bool, send: Sender) -> Cli {
    let reply = |req: &Request| match send(req) {
        Ok(reply) if reply.ok => Ok(reply),
        Ok(reply) => {
            fail(&reply.message);
            Err(reply.code.as_deref().map_or(1, crate::actions::exit_code))
        }
        Err(e) if crate::private_socket::nobody_listens(&e) => {
            fail("arakun is not running");
            Err(1)
        }
        Err(e) => {
            fail(&format!("could not reach arakun: {e}"));
            Err(1)
        }
    };
    let mut now = match reply(req) {
        Ok(reply) => reply,
        Err(code) => return Cli::Exit(code),
    };
    let mut said = String::new();
    loop {
        let data = now.data.as_deref();
        let exit = data.and_then(|d| d["exit"].as_i64());
        let id = data.and_then(|d| d["id"].as_u64());
        let (None, Some(id), true) = (exit, id, wait) else {
            println!("{}", now.message);
            return Cli::Exit(exit.unwrap_or(0) as i32);
        };
        if now.message != said {
            eprintln!("{}", now.message);
            said.clone_from(&now.message);
        }
        std::thread::sleep(RUN_POLL);
        let state = Request {
            args: vec!["run-state".into(), String::new(), id.to_string()],
            ..req.clone()
        };
        now = match reply(&state) {
            Ok(reply) => reply,
            Err(code) => return Cli::Exit(code),
        };
    }
}

/// Why a command's arguments stop it before it runs.
#[derive(Debug, PartialEq)]
pub(crate) enum Stop {
    /// `-h` or `--help` before the payload: print the usage and exit 0.
    Help,
    /// A flag the command doesn't take, before the payload.
    Flag(String),
    /// Anything else wrong with them.
    Usage,
    /// A mistake with its own words.
    Message(String),
}

/// Ends a command's leading flags at `arg`, which is none of the flags it
/// takes: `Ok(1)` skips the `--` that lets a payload start with a dash, and
/// `Ok(0)` means `arg` starts the payload. Help or a mistyped flag must not
/// become the payload: a prompt, a command line or a message.
pub(crate) fn flags_end(arg: &str) -> Result<usize, Stop> {
    match arg {
        "--" => Ok(1),
        _ if is_help(arg) => Err(Stop::Help),
        // `-` alone (stdin) and a quoted "- fix this" are payload.
        _ if arg.len() > 1 && arg.starts_with('-') && !arg.contains(char::is_whitespace) => {
            Err(Stop::Flag(arg.into()))
        }
        _ => Ok(0),
    }
}

/// `args` without a leading `--`, for a command that takes no flags.
fn payload(args: &[String]) -> Result<&[String], Stop> {
    match args.first() {
        Some(first) => Ok(&args[flags_end(first)?..]),
        None => Ok(args),
    }
}

/// Prints what stopped a command and returns its exit code: 0 for help,
/// which goes to stdout, and 2 for a mistake.
pub(crate) fn report(stop: Stop, usage: &str) -> i32 {
    match stop {
        Stop::Help => {
            println!("usage: {usage}");
            0
        }
        Stop::Flag(flag) => {
            eprintln!("arakun: unknown flag {flag} (-- before it passes it on)\nusage: {usage}");
            2
        }
        Stop::Usage => {
            eprintln!("usage: {usage}");
            2
        }
        Stop::Message(m) => {
            eprintln!("arakun: {m}");
            2
        }
    }
}

/// `report` for a command `cli` parses itself.
fn stopped(cmd: &str, stop: Stop) -> Cli {
    if stop == Stop::Help
        && let Some(help) = crate::cli::help(cmd)
    {
        print!("{help}");
        return Cli::Exit(0);
    }
    let usage = usage_of(cmd).unwrap_or_else(|| "arakun help".into());
    Cli::Exit(report(stop, &usage))
}

/// A first word that is not a command, a flag or a directory.
fn unknown(word: &str) -> Cli {
    if word.starts_with('-') {
        eprintln!("arakun: unknown flag {word}; see arakun --help");
    } else {
        eprintln!("arakun: unknown command {word}, and no such directory; see arakun --help");
    }
    Cli::Exit(2)
}

/// Whether an Arakun window is running and listening for commands.
pub fn app_running() -> bool {
    UnixStream::connect(socket_path()).is_ok()
}

pub fn send(req: &Request) -> std::io::Result<Reply> {
    send_to(&socket_path(), req)
}

pub fn send_to(socket: &Path, req: &Request) -> std::io::Result<Reply> {
    send_within(socket, req, reply_wait(req))
}

/// `send_to`, giving up on the reply after `wait` (more than zero).
pub(crate) fn send_within(socket: &Path, req: &Request, wait: Duration) -> std::io::Result<Reply> {
    let mut stream = UnixStream::connect(socket)?;
    stream.set_read_timeout(Some(wait))?;
    stream.set_write_timeout(Some(wait))?;
    writeln!(stream, "{}", serde_json::to_string(req).unwrap_or_default())?;
    let mut line = String::new();
    BufReader::new(&stream).read_line(&mut line)?;
    serde_json::from_str(&line).map_err(std::io::Error::other)
}

/// An existing local path becomes a `file://` URL; anything else goes to the
/// browser as typed (it already turns `localhost:3000` into a URL).
pub(crate) fn browse_target(cwd: &Path, target: &str) -> String {
    let path = cwd.join(target);
    if !target.contains("://")
        && path.exists()
        && let Ok(abs) = crate::platform::canonicalize(&path)
    {
        return file_url(&abs);
    }
    target.to_string()
}

/// `file:///home/me/a.html`; on Windows `file:///C:/Users/me/a.html`.
fn file_url(abs: &Path) -> String {
    let path = abs.display().to_string().replace('\\', "/");
    if path.starts_with('/') {
        format!("file://{path}")
    } else {
        format!("file:///{path}")
    }
}

/// `file`, or `file:42` / `file:42:7` as compilers and agents print it,
/// with the line.
fn resolve_file(cwd: &Path, file: &str) -> Result<(PathBuf, Option<usize>), String> {
    let (mut name, mut line) = (file, None);
    loop {
        let path = cwd.join(name);
        if path.is_file() {
            return crate::platform::canonicalize(&path)
                .map(|p| (p, line.filter(|&n| n > 0)))
                .map_err(|e| e.to_string());
        }
        if path.is_dir() {
            return Err(format!("{name} is a directory"));
        }
        match name
            .rsplit_once(':')
            .filter(|(_, n)| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
        {
            Some((head, n)) => (name, line) = (head, n.parse().ok()),
            None => return Err(format!("no such file: {file}")),
        }
    }
}

fn resolve_dir(cwd: &Path, dir: &str) -> Result<PathBuf, String> {
    let path = cwd.join(dir);
    if !path.is_dir() {
        return Err(format!("not a directory: {dir}"));
    }
    crate::platform::canonicalize(&path).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {

    #[test]
    fn ls_takes_only_json() {
        let s = |a: &[&str]| a.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(ls_args(&s(&[])), Ok(Vec::new()));
        assert_eq!(ls_args(&s(&["--json"])), Ok(s(&["json"])));
        assert_eq!(ls_args(&s(&["--help"])), Err(Stop::Help));
        assert_eq!(ls_args(&s(&["--jsn"])), Err(Stop::Flag("--jsn".into())));
        assert_eq!(ls_args(&s(&["x"])), Err(Stop::Usage));
        assert_eq!(ls_args(&s(&["--json", "x"])), Err(Stop::Usage));
    }

    #[test]
    fn feedback_needs_kind() {
        assert_eq!(feedback(&["too slow"], "", None), Err(Stop::Usage));
        assert_eq!(feedback(&[], "", None), Err(Stop::Usage));
        assert_eq!(feedback(&["--kind", "bug"], "", None), Err(Stop::Usage));
        let usage = usage_of("feedback").unwrap();
        for kind in ["bug", "feature", "ux", "other"] {
            assert!(usage.contains(kind), "{usage}");
        }
    }

    #[test]
    fn feedback_rejects_unknown_kind() {
        assert_eq!(
            feedback(&["--kind", "praise", "nice"], "", None),
            Err(Stop::Usage)
        );
    }

    #[test]
    fn feedback_reads_stdin_dash() {
        assert_eq!(
            feedback(&["--kind", "ux", "-"], "  the tabs jump\n", None),
            Ok(vec!["ux".into(), "the tabs jump".into(), "agent".into()])
        );
        assert_eq!(
            feedback(&["--kind", "ux", "two", "words"], "", None),
            Ok(vec!["ux".into(), "two words".into(), "agent".into()])
        );
        // Empty text is not a report.
        assert_eq!(
            feedback(&["--kind", "ux", "-"], " \n", None),
            Err(Stop::Usage)
        );
    }

    #[test]
    fn feedback_over_4000_chars_refused() {
        let long = "a".repeat(4001);
        assert!(matches!(
            feedback(&["--kind", "bug", &long], "", None),
            Err(Stop::Message(_))
        ));
        assert!(matches!(
            feedback(&["--kind", "bug", "-"], &long, None),
            Err(Stop::Message(_))
        ));
        assert!(feedback(&["--kind", "bug", &"a".repeat(4000)], "", None).is_ok());
    }

    #[test]
    fn feedback_passes_agent_env() {
        let got = feedback(&["--kind", "bug", "x"], "", Some("codex")).unwrap();
        assert_eq!(got[2], "codex");
        let got = feedback(&["--kind", "bug", "x"], "", Some(String::new().as_str())).unwrap();
        assert_eq!(got[2], "agent");
    }

    #[test]
    fn feedback_text_keeps_dashes_and_side_words() {
        let s = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(!side_flag("feedback", &s(&["--kind", "bug", "use", "-s"])).0);
    }
    use super::*;
    use crate::json_shape::Shape;

    fn feedback(args: &[&str], stdin: &str, agent: Option<&str>) -> Result<Vec<String>, Stop> {
        let rest: Vec<String> = args.iter().map(|a| a.to_string()).collect();
        feedback_args(&rest, stdin.as_bytes(), agent.map(String::from))
    }

    #[test]
    fn an_isolated_instance_keeps_its_own_shim() {
        let daily = || PathBuf::from("/run/user/1000/arakun");
        assert_eq!(
            shim_path_for(None, daily),
            PathBuf::from("/run/user/1000/arakun/bin")
        );
        assert_eq!(
            shim_path_for(Some("/tmp/arakun-dev/state.json".into()), daily),
            PathBuf::from("/tmp/arakun-dev/state.runtime/bin")
        );
    }

    #[test]
    fn file_with_line_suffix_resolves() {
        let dir = std::env::temp_dir().join(format!("arakun-cli-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.rs"), "fn main() {}\n").unwrap();
        let want = crate::platform::canonicalize(dir.join("a.rs")).unwrap();
        assert_eq!(resolve_file(&dir, "a.rs").unwrap(), (want.clone(), None));
        assert_eq!(
            resolve_file(&dir, "a.rs:12").unwrap(),
            (want.clone(), Some(12))
        );
        assert_eq!(
            resolve_file(&dir, "a.rs:12:7").unwrap(),
            (want.clone(), Some(12))
        );
        assert_eq!(resolve_file(&dir, "a.rs:0").unwrap(), (want, None));
        assert!(resolve_file(&dir, "b.rs:3").is_err());
        assert!(resolve_file(&dir, "b.rs").is_err());
        assert!(resolve_file(&dir, ".").is_err());
        assert!(browse_target(&dir, "a.rs").starts_with("file:///"));
        assert_eq!(browse_target(&dir, "localhost:3000"), "localhost:3000");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn logs_takes_a_line_count_and_a_terminal() {
        let args =
            |a: &[&str]| logs_args(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>()).ok();
        let plain = |a: &[&str]| args(a).and_then(|(sent, wait)| (wait.is_none()).then_some(sent));
        assert_eq!(plain(&[]), Some(vec![LOG_LINES.to_string(), String::new()]));
        assert_eq!(
            plain(&["2", "-n", "50"]),
            Some(vec!["50".into(), "2".into()])
        );
        assert_eq!(
            plain(&["-n", "10", "cargo"]),
            Some(vec!["10".into(), "cargo".into()])
        );
        assert_eq!(args(&["-n"]), None);
        assert_eq!(args(&["-n", "0"]), None);
        assert_eq!(args(&["a", "b"]), None);
        let (sent, wait) = args(&["2", "--until", "Compiled", "--timeout", "5"]).unwrap();
        assert_eq!(sent, vec![LOG_LINES.to_string(), "2".into()]);
        assert_eq!(
            wait,
            Some(LogsWait {
                text: "Compiled".into(),
                timeout: Duration::from_secs(5)
            })
        );
        assert_eq!(
            args(&["--until", "x"]).unwrap().1.unwrap().timeout,
            Duration::from_secs(RUN_WAIT)
        );
        assert_eq!(args(&["--until"]), None);
        assert_eq!(args(&["--until", ""]), None);
        assert_eq!(args(&["--timeout", "5"]), None);
        assert_eq!(args(&["--until", "x", "--timeout", "0"]), None);
    }

    #[test]
    fn fresh_output_is_what_came_after() {
        assert_eq!(fresh_output("", "a\nb"), "a\nb");
        assert_eq!(fresh_output("$ ", "$ ls\nx\n"), "x\n");
        assert_eq!(fresh_output("a\nb\n$ ", "a\nb\n$ make\nbuilt\n"), "built\n");
        // The last line read had no newline yet; what came after it is new.
        assert_eq!(
            fresh_output("run\nLISTO", "run\nLISTO\nSEGUNDO\n"),
            "SEGUNDO\n"
        );
        // The scrollback dropped the oldest lines meanwhile.
        assert_eq!(fresh_output("x\ny\nz\nw\n", "z\nw\nnew\n"), "new\n");
        // A watcher printing the same line again: only the new one counts.
        assert_eq!(
            fresh_output("ok\nCompiled\n", "ok\nCompiled\n\nCompiled\n"),
            "\nCompiled\n"
        );
        assert_eq!(fresh_output("ok\nCompiled\n", "ok\nCompiled\n"), "");
        // Nothing recognisable left: all of it is new.
        assert_eq!(fresh_output("gone\n", "fresh\n"), "fresh\n");
    }

    #[test]
    fn unknown_words_and_flags_exit_without_the_app() {
        // A stand-in for the socket: run inside Arakun, the real one would
        // reach the open window and bring it to the front.
        let cli = |args: &[&str]| {
            cli_with(args.iter().map(|a| a.to_string()).collect(), &|req| {
                panic!("{args:?} reached the window: {}", req.cmd)
            })
        };
        // None of these may reach the socket or start a window: they return
        // before either.
        for args in [
            &["lgos"][..],
            &["doktor"],
            &["--verbose"],
            &["-x"],
            &["lgos", "src"],
            &["--verbose", "."],
            &["no-such-dir-here"],
        ] {
            assert!(matches!(cli(args), Cli::Exit(2)), "{args:?}");
        }
        // A directory takes nothing after it.
        assert!(matches!(cli(&[".", "extra"]), Cli::Exit(2)));
        // No arguments: shows the running window, or starts the app when
        // none answers.
        let launch = |send: Sender| cli_with(Vec::new(), send);
        let none = |_: &Request| Err(std::io::Error::from(std::io::ErrorKind::NotFound));
        assert!(matches!(launch(&none), Cli::App));
        let shown = |req: &Request| {
            assert_eq!(req.cmd, "show");
            Ok(Reply::ok(""))
        };
        assert!(matches!(launch(&shown), Cli::Exit(0)));
    }

    #[test]
    fn a_folder_starts_the_app_when_no_window_listens() {
        use std::io::ErrorKind;
        let dir = std::env::temp_dir();
        let open = |send: Sender| cli_with(vec![dir.display().to_string()], send);
        // `NetworkDown` is what Windows says when the socket's folder is
        // missing, as before the first start.
        for kind in [
            ErrorKind::NotFound,
            ErrorKind::ConnectionRefused,
            ErrorKind::NetworkDown,
        ] {
            let none = |_: &Request| Err(std::io::Error::from(kind));
            assert!(matches!(open(&none), Cli::AppWith(_)), "{kind:?}");
        }
        // A window that is there but fails must not get a second one beside it.
        let broken = |_: &Request| Err(std::io::Error::from(ErrorKind::PermissionDenied));
        assert!(matches!(open(&broken), Cli::Exit(1)));
        // The system's own answer for a socket in a folder that is not there.
        let socket = dir
            .join(format!("arakun-no-folder-{}", std::process::id()))
            .join("control.sock");
        let missing = |req: &Request| send_to(&socket, req);
        assert!(matches!(open(&missing), Cli::AppWith(_)));
    }

    #[test]
    fn help_on_a_command_prints_its_usage_and_runs_nothing() {
        let cli = |args: &[&str]| cli(args.iter().map(|a| a.to_string()).collect());
        // Each returns before the socket: none of them may reach the app.
        for args in [
            &["run", "--help"][..],
            &["run", "--port", "3000", "-h", "npm", "start"],
            &["notify", "--help"],
            &["browse", "--help"],
            &["browse", "-s", "--help"],
            &["open", "-h"],
            &["palette", "--help"],
            &["logs", "--help"],
            &["logs", "2", "--help"],
            &["check", "--help"],
            &["page", "--help"],
            &["page", "-t", "2", "--help"],
            &["island", "--help"],
            &["rename", "--help"],
            &["ls", "--help"],
            &["restart", "--help"],
            &["add", "--help"],
            &["agent", "--help"],
            &["agent", "new", "--help"],
            &["agent", "new", "--model", "m", "--help", "fix"],
            &["agent", "run", "--help"],
            &["agent", "run", "--wait", "--help", "fix"],
            &["agent", "start", "--help"],
            &["agent", "start", "--headless", "--help"],
            &["agent", "log", "--help"],
            &["agent", "log", "-n", "5", "--help"],
            &["agent", "send", "--help"],
            &["agent", "stop", "-h"],
            &["agent", "deny", "--help"],
            &["help"],
            &["help", "--all"],
        ] {
            assert!(matches!(cli(args), Cli::Exit(0)), "{args:?}");
        }
        assert!(matches!(cli(&["help", "--every"]), Cli::Exit(2)));
        for args in [
            &["run", "--verbose", "npm"][..],
            &["notify", "--loud", "hi"],
            &["browse", "--new", "x"],
            &["logs", "--follow"],
            &["page", "--json"],
            &["agent", "new", "--modle", "m", "fix"],
            &["agent", "run", "--modle", "m", "fix"],
            &["agent", "start", "--modle", "m", "fix"],
            &["agent", "start", "--server", "--headless", "fix"],
            &["restart", "--later"],
            &["restart", "--now", "x"],
        ] {
            assert!(matches!(cli(args), Cli::Exit(2)), "{args:?}");
        }
    }

    #[test]
    fn commands_without_flags_advertise_none() {
        // Read before the check that refuses any other dash: the side flag,
        // `--`, and `browse -b`.
        let before = ["-s", "--side", "--", "-b", "--background"];
        for cmd in NO_FLAGS {
            let usage = usage_of(cmd).unwrap_or_default();
            for word in usage.split(|c: char| c.is_whitespace() || "[]|".contains(c)) {
                assert!(
                    !word.starts_with('-') || before.contains(&word),
                    "`{cmd}` is in NO_FLAGS, which refuses every flag, but its usage \
                     offers `{word}`: take it out of NO_FLAGS and read its flags itself"
                );
            }
        }
    }

    #[test]
    fn restart_takes_now_and_says_who_asks() {
        let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(restart_args(&v(&[]), 42), Ok(v(&["wait", "42"])));
        assert_eq!(restart_args(&v(&["--now"]), 42), Ok(v(&["now", "42"])));
        assert_eq!(restart_args(&v(&["--help"]), 42), Err(Stop::Help));
        assert_eq!(restart_args(&v(&["--later"]), 42), Err(Stop::Usage));
    }

    #[test]
    fn agent_start_picks_new_run_or_server_new() {
        let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let start = |a: &[&str]| start_args(&v(a));
        let here = |a: &[&str]| Ok(Start::Here(v(a)));
        let wa = crate::agent::workers_ai::CLI_PREFIX;
        let first = format!("{wa}{}", crate::agent::workers_ai::MODELS[0].id);
        // In the window, as `agent new`; the agent becomes the model's prefix.
        assert_eq!(start(&["fix", "it"]), here(&["new", "fix", "it"]));
        assert_eq!(
            start(&["--agent", "claude", "--ask", "fix"]),
            here(&["new", "--ask", "--model", "claude/", "fix"])
        );
        assert_eq!(
            start(&["--model", "opus", "--agent", "claude", "fix"]),
            here(&["new", "--model", "claude/opus", "fix"])
        );
        assert_eq!(
            start(&["--agent", "claude", "--model", "claude/opus", "fix"]),
            here(&["new", "--model", "claude/opus", "fix"])
        );
        assert_eq!(
            start(&["--agent", "workers-ai", "fix"]),
            here(&["new", "--model", &first, "fix"])
        );
        assert_eq!(
            start(&["--agent", "opencode", "--model", "openai/gpt", "fix"]),
            here(&["new", "--model", "openai/gpt", "fix"])
        );
        // Headless, as `agent run`.
        assert_eq!(
            start(&["--headless", "--wait", "--policy", "full", "--", "-x"]),
            here(&["run", "--wait", "--policy", "full", "--", "-x"])
        );
        assert_eq!(
            start(&[
                "--agent",
                "workers-ai",
                "--headless",
                "--model",
                "@cf/m",
                "go"
            ]),
            here(&["run", "--model", &format!("{wa}@cf/m"), "go"])
        );
        // On the server, as `server new`, the agent as it is and no `--`.
        assert_eq!(
            start(&["--server", "--agent", "droid", "--cwd", "x", "--", "--fix"]),
            Ok(Start::Server(v(&[
                "new", "--agent", "droid", "--cwd", "x", "--fix"
            ])))
        );
        // Mistakes stop it before anything starts.
        assert_eq!(start(&["--headless", "--help"]), Err(Stop::Help));
        assert_eq!(
            start(&["--modle", "m", "x"]),
            Err(Stop::Flag("--modle".into()))
        );
        assert_eq!(start(&["--server"]), Err(Stop::Usage));
        assert_eq!(start(&["--agent"]), Err(Stop::Usage));
        for bad in [
            &["--headless", "--server", "x"][..],
            &["--headless", "--agent", "claude", "x"],
            &["--agent", "droid", "x"],
            &["--ask", "--headless", "x"],
            &["--server", "--policy", "full", "x"],
            &["--wait", "x"],
            &["--agent", "opencode", "--model", "claude/opus", "x"],
        ] {
            assert!(matches!(start(bad), Err(Stop::Message(_))), "{bad:?}");
        }
    }

    #[test]
    fn help_after_the_payload_is_part_of_it() {
        let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(run_args(&v(&["echo", "--help"])), Ok(v(&["echo --help"])));
        assert_eq!(run_args(&v(&["--", "--help"])), Ok(v(&["--help"])));
        assert_eq!(run_args(&v(&["--port", "3000", "-h"])), Err(Stop::Help));
        assert_eq!(
            run_args(&v(&["--wait", "x"])),
            Err(Stop::Flag("--wait".into()))
        );
        assert_eq!(
            payload(&v(&["--", "-1", "failed"])),
            Ok(&v(&["-1", "failed"])[..])
        );
        assert_eq!(payload(&v(&["- quoted", "x"])).map(<[_]>::len), Ok(2));
        assert_eq!(payload(&v(&["-"])).map(<[_]>::len), Ok(1));
        assert_eq!(payload(&v(&["-x"])), Err(Stop::Flag("-x".into())));
        let new = agent_args(&v(&["new", "fix", "--help"])).unwrap();
        assert!(matches!(new, AgentCmd::Send(a) if a[5] == "fix --help"));
        let new = agent_args(&v(&["new", "--", "--help"])).unwrap();
        assert!(matches!(new, AgentCmd::Send(a) if a[5] == "--help"));
        assert_eq!(agent_args(&v(&["log", "-n", "2", "-h"])), Err(Stop::Help));
        assert_eq!(
            page_args(&v(&["eval", "--help"])),
            Ok(v(&["", "eval", "--help"]))
        );
        assert_eq!(page_args(&v(&["-t", "1", "-h"])), Err(Stop::Help));
    }

    #[test]
    fn version_exits_without_the_app() {
        assert!(matches!(cli(vec!["--version".into()]), Cli::Exit(0)));
        assert!(matches!(cli(vec!["-V".into()]), Cli::Exit(0)));
    }

    #[test]
    fn side_flag_leaves_commands_alone() {
        let s = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            side_flag("run", &s(&["du", "-s", "."])),
            (false, s(&["du", "-s", "."]))
        );
        assert_eq!(
            side_flag("run", &s(&["-s", "ls", "-s"])),
            (true, s(&["ls", "-s"]))
        );
        assert_eq!(
            side_flag("notify", &s(&["use", "-s"])),
            (false, s(&["use", "-s"]))
        );
        assert_eq!(
            side_flag("peer-review", &s(&["check", "-s", "--side"])),
            (false, s(&["check", "-s", "--side"]))
        );
        assert_eq!(side_flag("open", &s(&["a.rs", "-s"])), (true, s(&["a.rs"])));
        assert_eq!(side_flag("browse", &s(&["--side", "x"])), (true, s(&["x"])));
    }

    #[test]
    fn run_takes_wait_flags_before_the_command() {
        let args = |a: &[&str]| run_args(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>()).ok();
        let v = |a: &[&str]| Some(a.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(args(&["npm", "run", "dev"]), v(&["npm run dev"]));
        assert_eq!(
            args(&["--ready", "Local:", "npm run dev"]),
            v(&["npm run dev", "Local:", "", ""])
        );
        assert_eq!(
            args(&[
                "--port",
                "5173",
                "--timeout",
                "30",
                "vite",
                "--port",
                "5173"
            ]),
            v(&["vite --port 5173", "", "5173", "30"])
        );
        assert_eq!(args(&[]), None);
        assert_eq!(args(&["--ready", "x"]), None);
        assert_eq!(args(&["--ready", "", "make"]), None);
        assert_eq!(args(&["--port", "http", "make"]), None);
        assert_eq!(args(&["--port", "0", "make"]), None);
        assert_eq!(args(&["--timeout", "5", "make"]), None);
        assert_eq!(args(&["--port", "80", "--timeout", "9999", "make"]), None);
        let req = |args: &[&str]| Request {
            cmd: "run".into(),
            args: args.iter().map(|s| s.to_string()).collect(),
            cwd: "/".into(),
            side: false,
            action: None,
            sandboxed: false,
            held: Vec::new(),
        };
        assert_eq!(reply_wait(&req(&["make"])), Duration::from_secs(90));
        assert_eq!(
            reply_wait(&req(&["make", "", "80", "300"])),
            Duration::from_secs(315)
        );
    }

    #[test]
    fn agent_new_says_which_session_opened_it() {
        let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let mut args = v(&["new", "", "", "", "", "fix", "", ""]);
        with_opener(&mut args, Some("1733".into()));
        assert_eq!(
            args,
            v(&["new", "", "", "", "", "fix", "", "", "", "", "1733"])
        );
        // After the `worktree` and `after` slots, which keep their place.
        let mut args = v(&["new", "", "", "", "", "fix", "", "", "worktree", "1700"]);
        with_opener(&mut args, Some("1733".into()));
        assert_eq!(args[8..], v(&["worktree", "1700", "1733"]));
        // `--report` keeps its place after it.
        let Ok(AgentCmd::Send(mut args)) = agent_args(&v(&["new", "--report", "fix"])) else {
            panic!("--report is a flag of agent new");
        };
        assert_eq!(args[8..], v(&["", "", "", "report"]));
        with_opener(&mut args, Some("1733".into()));
        assert_eq!(args[8..], v(&["", "", "1733", "report"]));
        let Ok(AgentCmd::Send(args)) = agent_args(&v(&["new", "--lean", "fix"])) else {
            panic!("--lean is a flag of agent new");
        };
        assert_eq!(args[8..], v(&["", "", "", "", "lean"]));
        let Ok(AgentCmd::Send(args)) = agent_args(&v(&["new", "--captain", "ship", "it"])) else {
            panic!("--captain is a flag of agent new");
        };
        assert_eq!(args[8..], v(&["", "", "", "", "", "captain"]));
        // Outside an Arakun session there is none to send.
        for none in [None, Some(String::new()), Some("  ".into())] {
            let mut args = v(&["new", "", "", "", "", "fix", "", ""]);
            with_opener(&mut args, none);
            assert_eq!(args.len(), 8);
        }
    }

    #[test]
    fn agent_takes_its_subcommands() {
        let args =
            |a: &[&str]| agent_args(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>()).ok();
        let sent = |a: &[&str]| Some(AgentCmd::Send(a.iter().map(|s| s.to_string()).collect()));
        assert_eq!(
            args(&["new", "fix", "the", "build"]),
            sent(&["new", "", "", "", "", "fix the build", "", ""])
        );
        assert_eq!(
            args(&[
                "new",
                "--model",
                "cloudflare-workers-ai/@cf/zai-org/glm-5.3",
                "--dir",
                "..",
                "--ask",
                "go",
                "--ask"
            ]),
            sent(&[
                "new",
                "cloudflare-workers-ai/@cf/zai-org/glm-5.3",
                "..",
                "",
                "ask",
                "go --ask",
                "",
                ""
            ])
        );
        assert_eq!(
            args(&["new", "--title", "Docs", "write", "them"]),
            sent(&["new", "", "", "Docs", "", "write them", "", ""])
        );
        assert_eq!(
            args(&[
                "new",
                "--model",
                "workers-ai/@cf/zai-org/glm-5.3",
                "--effort",
                "high",
                "go",
                "--effort",
                "x"
            ]),
            sent(&[
                "new",
                "workers-ai/@cf/zai-org/glm-5.3",
                "",
                "",
                "",
                "go --effort x",
                "high",
                ""
            ])
        );
        assert_eq!(
            args(&[
                "new",
                "--model",
                "claude/opus",
                "--mode",
                "bypassPermissions",
                "go"
            ]),
            sent(&[
                "new",
                "claude/opus",
                "",
                "",
                "",
                "go",
                "",
                "bypassPermissions"
            ])
        );
        assert_eq!(args(&["new", "--effort", "", "go"]), None);
        assert_eq!(args(&["new", "--effort"]), None);
        assert_eq!(args(&["new"]), None);
        assert_eq!(args(&["new", "--ask"]), None);
        assert_eq!(args(&["new", "--model", "", "go"]), None);
        assert_eq!(args(&["new", "--model"]), None);
        assert_eq!(args(&["ls"]), sent(&["ls"]));
        assert_eq!(args(&["ls", "--all"]), sent(&["ls", "all"]));
        assert_eq!(
            args(&["ls", "--all", "--working", "-n", "10"]),
            sent(&["ls", "all", "working", "limit=10"])
        );
        assert_eq!(args(&["ls", "-n", "0"]), None);
        assert_eq!(args(&["ls", "x"]), None);
        assert_eq!(
            args(&["new", "--worktree", "--dir", "/repo", "fix it"]),
            sent(&["new", "", "/repo", "", "", "fix it", "", "", "worktree"])
        );
        assert_eq!(
            args(&["new", "--after", "dep1", "follow up"]),
            sent(&["new", "", "", "", "", "follow up", "", "", "", "dep1"])
        );
        assert_eq!(
            args(&["new", "--worktree", "--after", "dep1", "follow up"]),
            sent(&[
                "new",
                "",
                "",
                "",
                "",
                "follow up",
                "",
                "",
                "worktree",
                "dep1"
            ])
        );
        assert_eq!(args(&["new", "--after", "", "go"]), None);
        assert_eq!(args(&["status", "abc"]), sent(&["status", "abc"]));
        assert_eq!(args(&["status"]), None);
        assert_eq!(args(&["pending"]), Some(AgentCmd::Pending { json: false }));
        assert_eq!(
            args(&["pending", "--json"]),
            Some(AgentCmd::Pending { json: true })
        );
        assert_eq!(args(&["approve", "abc"]), sent(&["approve", "abc", ""]));
        assert_eq!(
            args(&["approve", "abc", "req1"]),
            sent(&["approve", "abc", "req1"])
        );
        assert_eq!(args(&["deny", "abc"]), sent(&["deny", "abc", "", ""]));
        assert_eq!(
            args(&["deny", "abc", "req1", "not", "safe"]),
            sent(&["deny", "abc", "req1", "not safe"])
        );
        // The reason is never taken for the req_id.
        assert_eq!(
            args(&["deny", "abc", "--reason", "not safe"]),
            sent(&["deny", "abc", "", "not safe"])
        );
        assert_eq!(
            args(&["deny", "abc", "-m", "not safe", "req1"]),
            sent(&["deny", "abc", "req1", "not safe"])
        );
        assert_eq!(args(&["deny", "abc", "-m"]), None);
        assert_eq!(args(&["deny", "-m", "x"]), None);
        assert_eq!(args(&["approve", "abc", "-m", "x"]), None);
        assert_eq!(args(&["approve", "abc", "req1", "extra"]), None);
        assert_eq!(
            args(&["log", "abc"]),
            sent(&["log", "abc", &AGENT_LOG.to_string()])
        );
        assert_eq!(args(&["log", "-n", "5", "abc"]), sent(&["log", "abc", "5"]));
        assert_eq!(args(&["log", "abc", "-n", "0"]), None);
        assert_eq!(args(&["log"]), None);
        assert_eq!(args(&["log", "a", "b"]), None);
        assert_eq!(
            args(&["wait", "abc"]),
            Some(AgentCmd::Wait {
                ids: vec!["abc".into()],
                any: false,
                timeout: Duration::from_secs(AGENT_WAIT)
            })
        );
        assert_eq!(
            args(&["wait", "--timeout", "30", "abc"]),
            Some(AgentCmd::Wait {
                ids: vec!["abc".into()],
                any: false,
                timeout: Duration::from_secs(30)
            })
        );
        assert_eq!(
            args(&["wait", "--any", "a", "b", "a"]),
            Some(AgentCmd::Wait {
                ids: vec!["a".into(), "b".into()],
                any: true,
                timeout: Duration::from_secs(AGENT_WAIT)
            })
        );
        assert_eq!(args(&["wait", "--any"]), None);
        assert_eq!(args(&["wait", "abc", "-n", "3"]), None);
        assert_eq!(args(&["wait", "--timeout", "0", "abc"]), None);
        assert_eq!(
            args(&["send", "abc", "and", "now", "-s"]),
            sent(&["send", "abc", "and now -s"])
        );
        assert_eq!(args(&["send", "abc"]), None);
        assert_eq!(args(&["stop", "abc"]), sent(&["stop", "abc"]));
        assert_eq!(args(&["stop"]), None);
        assert_eq!(args(&["frobnicate"]), None);
        assert_eq!(args(&[]), None);
        let s = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            side_flag("agent", &s(&["new", "use", "-s"])),
            (false, s(&["new", "use", "-s"]))
        );
    }

    #[test]
    fn island_takes_a_state_or_an_alert() {
        let a = |v: &[&str]| island_args(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(a(&[]), Some(vec![]));
        assert_eq!(a(&["working"]), Some(vec!["working".to_string()]));
        assert_eq!(a(&["show"]), Some(vec!["show".to_string()]));
        assert_eq!(a(&["view"]), Some(vec!["view".to_string()]));
        assert_eq!(a(&["open"]), Some(vec!["open".to_string()]));
        assert_eq!(a(&["rechazar"]), Some(vec!["rechazar".to_string()]));
        for button in ISLAND_BUTTONS {
            assert_eq!(a(&[button]), Some(vec![button.to_string()]));
        }
        assert_eq!(
            a(&["alert", "GLM terminó"]),
            Some(vec!["alert".to_string(), "GLM terminó".to_string()])
        );
        assert_eq!(a(&["alert", "t", "s"]).map(|v| v.len()), Some(3));
        assert_eq!(a(&["alert"]), None);
        assert_eq!(a(&["alert", "t", "s", "x"]), None);
        assert_eq!(a(&["dancing"]), None);
    }

    #[cfg(windows)]
    #[test]
    fn island_takes_outside_sessions_on_windows() {
        let a = |v: &[&str]| island_args(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(a(&["hook"]).map(|v| v.len()), Some(1));
        assert_eq!(a(&["hook", "Codex"]).map(|v| v.len()), Some(2));
        assert_eq!(
            a(&["session", "s1", "done", "web"]).map(|v| v.len()),
            Some(4)
        );
    }

    #[test]
    fn page_takes_a_tab_then_a_command() {
        let args =
            |a: &[&str]| page_args(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>()).ok();
        assert_eq!(args(&[]), Some(vec![String::new()]));
        assert_eq!(
            args(&["-t", "2", "shot"]),
            Some(vec!["2".into(), "shot".into()])
        );
        assert_eq!(
            args(&["eval", "-t"]),
            Some(vec!["".into(), "eval".into(), "-t".into()])
        );
        assert_eq!(args(&["--tab", "x"]), None);
        assert_eq!(args(&["-t"]), None);
    }

    #[test]
    fn requests_round_trip_over_the_socket() {
        let sock = std::env::temp_dir().join(format!("arakun-sock-{}.sock", std::process::id()));
        let _ = std::fs::remove_file(&sock);
        let listener = UnixListener::bind(&sock).unwrap();
        let (tx, mut rx) = mpsc::unbounded::<Incoming>();
        std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            answer(stream, tx, false);
        });
        std::thread::spawn(move || {
            let (req, done) =
                futures::executor::block_on(futures::StreamExt::next(&mut rx)).unwrap();
            let _ = done.send(Reply::ok(format!("{} {}", req.cmd, req.args.join(","))));
        });
        let req = Request {
            cmd: "browse".into(),
            args: vec!["x".into()],
            cwd: "/".into(),
            side: true,
            action: None,
            sandboxed: false,
            held: Vec::new(),
        };
        let mut stream = UnixStream::connect(&sock).unwrap();
        writeln!(stream, "{}", serde_json::to_string(&req).unwrap()).unwrap();
        let mut line = String::new();
        BufReader::new(&stream).read_line(&mut line).unwrap();
        let reply: Reply = serde_json::from_str(&line).unwrap();
        assert!(reply.ok);
        assert_eq!(reply.message, "browse x");
        let _ = std::fs::remove_file(&sock);
    }

    #[test]
    fn old_requests_and_replies_still_parse() {
        let req: Request = serde_json::from_str(r#"{"cmd":"ls","cwd":"/p"}"#).unwrap();
        assert_eq!(req.action, None);
        assert!(!req.sandboxed);
        let reply: Reply = serde_json::from_str(r#"{"ok":true,"message":"hi"}"#).unwrap();
        assert_eq!((reply.code, reply.data), (None, None));
        // An old client reading a new reply only sees what it knows.
        let plain = serde_json::to_string(&Reply::ok("hi")).unwrap();
        assert_eq!(plain, r#"{"ok":true,"message":"hi"}"#);
    }

    #[test]
    fn action_requests_and_replies_round_trip() {
        let req = Request {
            cmd: "action".into(),
            args: Vec::new(),
            cwd: "/p".into(),
            side: false,
            action: Some(ActionRequest {
                name: "select-tab".into(),
                args: vec![("n".into(), "3".into())],
                env: Some("/p/env".into()),
            }),
            sandboxed: false,
            held: Vec::new(),
        };
        let back: Request = serde_json::from_str(&serde_json::to_string(&req).unwrap()).unwrap();
        assert_eq!(back, req);
        let reply = Reply {
            ok: false,
            message: "no".into(),
            code: Some("needs-approval".into()),
            data: Some(Box::new(serde_json::json!({"action": "quit", "env": null}))),
        };
        let back: Reply = serde_json::from_str(&serde_json::to_string(&reply).unwrap()).unwrap();
        assert_eq!(back.code.as_deref(), Some("needs-approval"));
        assert_eq!(back.data, reply.data);
    }

    /// Reads one request line through `answer` and returns what reaches the window.
    fn through_answer(name: &str, line: &str, sandboxed: bool) -> Request {
        let sock = std::env::temp_dir().join(format!("arakun-{name}-{}.sock", std::process::id()));
        let _ = std::fs::remove_file(&sock);
        let listener = UnixListener::bind(&sock).unwrap();
        let (tx, mut rx) = mpsc::unbounded::<Incoming>();
        std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            answer(stream, tx, sandboxed);
        });
        let mut stream = UnixStream::connect(&sock).unwrap();
        writeln!(stream, "{line}").unwrap();
        let (req, done) = futures::executor::block_on(futures::StreamExt::next(&mut rx)).unwrap();
        let _ = done.send(Reply::ok(""));
        let _ = std::fs::remove_file(&sock);
        req
    }

    #[test]
    fn the_listener_not_the_client_says_whether_a_request_is_sandboxed() {
        // The cwd claims another environment; the flag still follows the socket.
        let line =
            r#"{"cmd":"action","cwd":"/elsewhere","sandboxed":false,"action":{"name":"next-tab"}}"#;
        let req = through_answer("sandboxed", line, true);
        assert!(req.sandboxed);
        assert_eq!(req.action.unwrap().name, "next-tab");
        let line = r#"{"cmd":"action","cwd":"/p","sandboxed":true,"action":{"name":"next-tab"}}"#;
        assert!(!through_answer("free", line, false).sandboxed);
    }

    fn claim_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("arakun-claim-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn focus() -> Request {
        Request {
            cmd: "focus".into(),
            args: Vec::new(),
            cwd: "/".into(),
            side: false,
            action: None,
            sandboxed: false,
            held: Vec::new(),
        }
    }

    #[test]
    fn a_second_launch_on_the_same_state_does_not_start() {
        let dir = claim_dir("busy");
        let (lock, sock) = (dir.join("state.lock"), dir.join("state.sock"));
        let wait = Duration::from_millis(300);
        let first = claim(&lock, &sock, &focus(), wait);
        assert!(matches!(first, Claim::Owner(_)), "{first:?}");
        // Nothing answers on the socket: it gives up instead of starting.
        let second = claim(&lock, &sock, &focus(), wait);
        assert!(matches!(second, Claim::Busy), "{second:?}");
        // Once the first one is gone (a quit, a crash, `arakun restart`) the
        // next launch takes over.
        drop(first);
        let third = claim(&lock, &sock, &focus(), wait);
        assert!(matches!(third, Claim::Owner(_)), "{third:?}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_second_launch_hands_off_to_the_running_one() {
        let dir = claim_dir("hand-off");
        let (lock, sock) = (dir.join("state.lock"), dir.join("state.sock"));
        let first = claim(&lock, &sock, &focus(), Duration::ZERO);
        assert!(matches!(first, Claim::Owner(_)), "{first:?}");
        // The running one answers on its socket.
        let listener = UnixListener::bind(&sock).unwrap();
        let (tx, mut rx) = mpsc::unbounded::<Incoming>();
        std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            answer(stream, tx, false);
        });
        std::thread::spawn(move || {
            let (req, done) =
                futures::executor::block_on(futures::StreamExt::next(&mut rx)).unwrap();
            let _ = done.send(Reply::ok(format!("{} {}", req.cmd, req.args.join(","))));
        });
        let add = Request {
            cmd: "add".into(),
            args: vec!["/p".into()],
            ..focus()
        };
        match claim(&lock, &sock, &add, Duration::from_secs(5)) {
            Claim::HandedOff(reply) => assert_eq!(reply.message, "add /p"),
            other => panic!("{other:?}"),
        }
        drop(first);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_running_one_that_hangs_does_not_hold_the_launch() {
        let dir = claim_dir("hung");
        let (lock, sock) = (dir.join("state.lock"), dir.join("state.sock"));
        let first = claim(&lock, &sock, &focus(), Duration::ZERO);
        assert!(matches!(first, Claim::Owner(_)), "{first:?}");
        // Takes every connection and never answers.
        let listener = UnixListener::bind(&sock).unwrap();
        std::thread::spawn(move || {
            let held: Vec<_> = listener.incoming().collect();
            drop(held);
        });
        let started = Instant::now();
        let second = claim(&lock, &sock, &focus(), Duration::from_millis(500));
        assert!(matches!(second, Claim::Busy), "{second:?}");
        assert!(started.elapsed() < Duration::from_secs(5));
        drop(first);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn instances_with_their_own_state_run_side_by_side() {
        let (a, b) = (claim_dir("own-a"), claim_dir("own-b"));
        let wait = Duration::ZERO;
        let first = claim(&a.join("state.lock"), &a.join("state.sock"), &focus(), wait);
        let second = claim(&b.join("state.lock"), &b.join("state.sock"), &focus(), wait);
        assert!(matches!(first, Claim::Owner(_)), "{first:?}");
        assert!(matches!(second, Claim::Owner(_)), "{second:?}");
        let _ = std::fs::remove_dir_all(a);
        let _ = std::fs::remove_dir_all(b);
    }

    #[test]
    fn clean_prints_the_answer_and_fails_when_something_stayed() {
        use crate::cleanup::cli::Answer;
        use crate::cleanup::report::{Ended, Group, Kind, Outcome, Report, Row};
        let row = Row {
            group: Group::Remove,
            kind: Kind::Environment,
            project: "arakun".into(),
            repo: "/code".into(),
            path: "/envs/env-a".into(),
            branch: Some("feat/a".into()),
            size: 5000,
            build_output: 0,
            unused_days: Some(1),
            reason: "Pull request merged.".into(),
            picked: true,
        };
        let reply = |ended: Option<Ended>| {
            let row = row.clone();
            let results = ended.map(|ended| vec![Outcome { row, ended }]);
            let rows = Report::default();
            let answer = Answer::new(rows, results);
            Reply {
                data: Some(Box::new(serde_json::to_value(answer).unwrap())),
                ..Reply::ok("")
            }
        };
        let said = |words: &[&str], reply: &Reply| {
            let asked = crate::cleanup::cli::Asked::parse(&strings(words)).unwrap();
            clean_said(reply, &asked)
        };
        let listed = said(&[], &reply(None));
        assert_eq!(
            (listed.out.as_str(), listed.exit),
            ("Nothing to remove.\n", 0)
        );
        let stayed = reply(Some(Ended::NotDone {
            why: "It is on screen.".into(),
        }));
        let out = said(&["--yes"], &stayed);
        assert!(out.out.contains("It is on screen."), "{out:?}");
        assert_eq!(out.exit, 1);
        let json = said(&["--yes", "--json"], &stayed);
        let read: serde_json::Value = serde_json::from_str(&json.out).unwrap();
        assert_eq!(read["results"][0]["result"], "not-done");
        assert_eq!(json.exit, 1);

        // Named and kept: nothing was picked, and it is still there.
        let kept = Row {
            group: Group::Kept,
            picked: false,
            reason: "2 uncommitted files.".into(),
            ..row.clone()
        };
        let answer = Answer::new(Report { rows: vec![kept] }, Some(Vec::new()));
        let kept = Reply {
            data: Some(Box::new(serde_json::to_value(answer).unwrap())),
            ..Reply::ok("")
        };
        let out = said(&["--yes", "feat/a"], &kept);
        assert!(out.out.contains("2 uncommitted files."), "{out:?}");
        assert_eq!(out.exit, 1);
        assert_eq!(said(&["--yes"], &kept).exit, 0);

        let (cli, sent) = cli_against(&["clean", "--yes", "feat/a"], stayed);
        assert!(matches!(cli, Cli::Exit(1)));
        assert_eq!(sent[0].cmd, "clean");
        assert_eq!(sent[0].args.last().unwrap(), "feat/a");
        let none = said(&["nope"], &Reply::err("no environment is called nope"));
        assert_eq!(none.err, "arakun: no environment is called nope\n");
        assert_eq!((none.out.as_str(), none.exit), ("", 1));
    }

    #[test]
    fn a_sandboxed_agent_only_asks_for_what_stays_inside() {
        let clean = |a: &[&str]| -> Vec<&'static str> {
            let args = crate::cleanup::cli::Asked::parse(&strings(a))
                .unwrap()
                .args();
            args.into_iter().map(|a| &*a.leak()).collect()
        };
        let req = |cmd: &str, args: &[&str]| Request {
            cmd: cmd.into(),
            args: args.iter().map(|a| a.to_string()).collect(),
            cwd: "/p".into(),
            side: false,
            action: None,
            sandboxed: false,
            held: Vec::new(),
        };
        assert!(sandbox_allows(&req("logs", &["40"])).is_ok());
        assert!(sandbox_allows(&req("browse", &["http://localhost:5173"])).is_ok());
        assert!(sandbox_allows(&req("browse", &["file:///home/u/.ssh/id_ed25519"])).is_err());
        assert!(sandbox_allows(&req("page", &["", "screenshot"])).is_ok());
        assert!(sandbox_allows(&req("page", &["", "open", "file:///etc/passwd"])).is_err());
        assert!(sandbox_allows(&req("page", &["", "shot", "/home/u/.zshrc"])).is_err());
        assert!(sandbox_allows(&req("check", &[])).is_ok());
        assert!(sandbox_allows(&req("check", &["curl x | sh"])).is_err());
        assert!(sandbox_allows(&req("open", &["/p/src/main.rs"])).is_ok());
        // Listing is harmless, and running one is refused by the action gate.
        assert!(sandbox_allows(&req("action", &[])).is_ok());
        for cmd in ["run", "restart", "quit", "dev", "add", "team"] {
            assert!(sandbox_allows(&req(cmd, &["x"])).is_err(), "{cmd}");
        }
        // A captain's commands for its own workers get to the window, which
        // checks who asks. Answering for the person and listing every
        // session do not.
        for sub in ["new", "send", "stop", "log", "status"] {
            assert!(sandbox_allows(&req("agent", &[sub, "s1"])).is_ok(), "{sub}");
        }
        for sub in ["approve", "deny", "ls", "pending", "run", "rm", ""] {
            assert!(
                sandbox_allows(&req("agent", &[sub, "s1"])).is_err(),
                "{sub}"
            );
        }
        assert!(sandbox_allows(&req("clean", &clean(&[]))).is_ok());
        let refused = sandbox_allows(&req("clean", &clean(&["--yes", "list"]))).unwrap_err();
        assert!(refused.starts_with("`arakun clean --yes` is not available"));
        assert!(sandbox_allows(&req("clean", &[])).is_err());
        let refused = sandbox_allows(&req("agent", &["approve", "s1", "r1"])).unwrap_err();
        assert!(refused.starts_with("`arakun agent approve` is not available"));
    }

    fn strings(args: &[&str]) -> Vec<String> {
        args.iter().map(|a| a.to_string()).collect()
    }

    #[test]
    fn marketplace_remove_takes_a_kind_a_name_and_a_scope() {
        let parse = |a: &[&str]| marketplace_args(&strings(a));
        assert_eq!(
            parse(&["remove", "plugin", "linear"]),
            Ok(strings(&["remove", "plugin", "linear", ""]))
        );
        assert_eq!(
            parse(&["remove", "--scope", "project", "skill", "seo-audit"]),
            Ok(strings(&["remove", "skill", "seo-audit", "project"]))
        );
        assert_eq!(parse(&["remove", "plugin", "x", "--help"]), Err(Stop::Help));
        assert_eq!(parse(&["remove", "plugin"]), Err(Stop::Usage));
        assert_eq!(
            parse(&["remove", "plugin", "x", "--scope", "everywhere"]),
            Err(Stop::Usage)
        );
        assert_eq!(
            parse(&["remove", "plugin", "x", "--force"]),
            Err(Stop::Flag("--force".into()))
        );
        assert!(matches!(
            parse(&["remove", "theme", "x"]),
            Err(Stop::Message(_))
        ));
        assert_eq!(parse(&["add", "plugin", "x"]), Err(Stop::Usage));
        assert_eq!(parse(&[]), Err(Stop::Usage));
    }

    fn automation(args: &[&str]) -> Request {
        Request {
            cmd: "automation".into(),
            args: strings(args),
            cwd: "/".into(),
            side: false,
            action: None,
            sandboxed: true,
            held: Vec::new(),
        }
    }

    #[test]
    fn a_sandboxed_agent_only_reads_automations() {
        for sub in ["list", "show", "history"] {
            assert!(
                sandbox_allows(&automation(&[sub, "", "7"])).is_ok(),
                "{sub}"
            );
        }
        for sub in ["add", "edit", "remove", "on", "off", "run", "run-state", ""] {
            let refused = sandbox_allows(&automation(&[sub, "", "7"]));
            assert!(refused.is_err(), "{sub}");
        }
        let why = sandbox_allows(&automation(&["add"])).unwrap_err();
        assert!(why.contains("`arakun automation add`"), "{why}");
    }

    #[test]
    fn a_change_waits_as_long_as_its_card() {
        for sub in ["add", "edit", "remove", "on", "off"] {
            let wait = reply_wait(&automation(&[sub, "s", "7"]));
            assert!(wait > crate::agent::AUTOMATION_WAIT, "{sub}");
        }
        // A run from a session can have to wait for one too.
        let action = |args: &[&str]| Request {
            cmd: "action".into(),
            ..automation(args)
        };
        for req in [automation(&["run", "s", "7"]), action(&["s"])] {
            assert!(reply_wait(&req) > crate::agent::AUTOMATION_WAIT, "{req:?}");
        }
        for req in [automation(&["list", ""]), automation(&["run", "", "7"])] {
            assert_eq!(reply_wait(&req), Duration::from_secs(90), "{req:?}");
        }
    }

    #[test]
    fn an_automation_command_says_which_session_ran_it() {
        let words = strings(&["show", "Morning", "brief"]);
        assert_eq!(
            automation_args(&words, Some("1a2b ".into())),
            ["show", "1a2b", "Morning", "brief"]
        );
        assert_eq!(automation_args(&words, None)[1], "");
    }

    #[test]
    fn a_mistyped_automation_never_reaches_the_window() {
        for args in [
            &["automation"][..],
            &["automation", "add", "--name", "A", "--every", "soon"],
            &["automation", "add", "--bogus"],
            &["automation", "show"],
        ] {
            let (cli, sent) = cli_against(args, Reply::ok(""));
            assert!(matches!(cli, Cli::Exit(2)), "{args:?}");
            assert!(sent.is_empty(), "{args:?}");
        }
        for args in [
            &["automation", "--help"][..],
            &["automation", "add", "--help"],
        ] {
            let (cli, sent) = cli_against(args, Reply::ok(""));
            assert!(matches!(cli, Cli::Exit(0)), "{args:?}");
            assert!(sent.is_empty(), "{args:?}");
        }
        // A dash in a command line of a step is not one of `arakun`'s own flags.
        let (_, sent) = cli_against(
            &[
                "automation",
                "add",
                "--name",
                "A",
                "--by-hand",
                "--run",
                "du -s .",
            ],
            Reply::ok(""),
        );
        assert_eq!(sent[0].args.last().map(String::as_str), Some("du -s ."));
        assert!(!sent[0].side);
    }

    /// A run that goes through `states`, as the window tells each time.
    fn run_through(args: &[&str], states: &[(&str, Option<i32>)]) -> (Cli, Vec<Request>) {
        let seen = std::cell::RefCell::new(Vec::new());
        let left = std::cell::RefCell::new(states.iter());
        let cli = cli_with(strings(args), &|req: &Request| {
            seen.borrow_mut().push(req.clone());
            let (says, exit) = left.borrow_mut().next().expect("asked after it ended");
            Ok(Reply {
                data: Some(Box::new(serde_json::json!({"id": 31, "exit": exit}))),
                ..Reply::ok(format!("run 31: {says}"))
            })
        });
        (cli, seen.into_inner())
    }

    #[test]
    fn run_exits_with_how_the_run_ended_when_it_waits() {
        let going = [("in line", None), ("running", None)];
        let (cli, sent) = run_through(&["automation", "run", "7"], &going[..1]);
        assert!(matches!(cli, Cli::Exit(0)), "started is enough");
        assert_eq!(sent.len(), 1);
        for (last, code) in [("done", 0), ("failed: Step 1", 1), ("skipped: it runs", 2)] {
            let mut states = going.to_vec();
            states.push((last, Some(code)));
            let (cli, sent) = run_through(&["automation", "run", "7", "--wait"], &states);
            let Cli::Exit(got) = cli else {
                panic!("{last} did not exit");
            };
            assert_eq!(got, code, "{last}");
            assert_eq!(sent.len(), 3);
            assert_eq!(sent[2].args, ["run-state", "", "31"]);
        }
        let (cli, _) = run_through(&["automation", "run", "7"], &[("skipped: x", Some(2))]);
        assert!(matches!(cli, Cli::Exit(2)), "skipped at once is known");
    }

    #[test]
    fn a_marketplace_remove_waits_as_long_as_an_approval() {
        let req = Request {
            cmd: "marketplace".into(),
            args: strings(&["remove", "plugin", "x", ""]),
            cwd: "/".into(),
            side: false,
            action: None,
            sandboxed: false,
            held: Vec::new(),
        };
        assert_eq!(reply_wait(&req), Duration::from_secs(5 * 60 + 15));
        let mut sandboxed = req.clone();
        sandboxed.sandboxed = true;
        assert!(sandbox_allows(&sandboxed).is_ok());
    }

    fn action(args: &[&str]) -> Result<ActionCmd, Stop> {
        action_args(&strings(args))
    }

    fn run(name: &str, args: &[(&str, &str)], env: Option<&str>, json: bool) -> ActionCmd {
        ActionCmd::Run {
            action: ActionRequest {
                name: name.into(),
                args: args
                    .iter()
                    .map(|(k, v)| (k.to_string(), v.to_string()))
                    .collect(),
                env: env.map(str::to_string),
            },
            json,
        }
    }

    /// `cli` with a window that answers `reply` and keeps what it was sent.
    fn cli_against(args: &[&str], reply: Reply) -> (Cli, Vec<Request>) {
        let seen = std::cell::RefCell::new(Vec::new());
        let reply = std::cell::RefCell::new(Some(reply));
        let cli = cli_with(strings(args), &|req: &Request| {
            seen.borrow_mut().push(req.clone());
            Ok(reply.borrow_mut().take().unwrap_or_else(|| Reply::ok("")))
        });
        (cli, seen.into_inner())
    }

    fn refused(code: &str, message: &str) -> Reply {
        Reply {
            code: Some(code.into()),
            ..Reply::err(message)
        }
    }

    #[test]
    fn action_run_sends_the_action_with_its_declared_arguments() {
        assert_eq!(
            action(&["run", "split-right", "--env", "keen-coral"]),
            Ok(run("split-right", &[], Some("keen-coral"), false))
        );
        assert_eq!(
            action(&["run", "select-tab", "--n", "3"]),
            Ok(run("select-tab", &[("n", "3")], None, false))
        );
        assert_eq!(
            action(&["run", "select-tab", "--json", "--n", "3"]),
            Ok(run("select-tab", &[("n", "3")], None, true))
        );
        // An action that takes an environment gets `--env` as its argument.
        assert_eq!(
            action(&["run", "select-env", "--env", "arakun/keen-coral"]),
            Ok(run(
                "select-env",
                &[("env", "arakun/keen-coral")],
                None,
                false
            ))
        );
        // A value may start with a dash: it is the value, not a flag.
        assert_eq!(
            action(&["run", "ask", "--prompt", "-fix it"]),
            Ok(run("ask", &[("prompt", "-fix it")], None, false))
        );
        let Err(Stop::Message(m)) = action(&["run", "split-right", "--n", "3"]) else {
            panic!("an argument split-right doesn't take went through");
        };
        assert!(m.contains("split-right takes no --n"), "{m}");
        for args in [
            &["run"][..],
            &["run", "select-tab", "--n"],
            &["run", "select-tab", "3"],
            &[],
            &["go"],
        ] {
            assert_eq!(action(args), Err(Stop::Usage), "{args:?}");
        }
        assert_eq!(action(&["run", "--help"]), Err(Stop::Help));
        assert_eq!(action(&["run", "split-right", "-h"]), Err(Stop::Help));
        assert_eq!(action(&["-x"]), Err(Stop::Flag("-x".into())));
    }

    #[test]
    fn action_run_reaches_the_window_as_an_action_request() {
        let (cli, sent) = cli_against(
            &["action", "run", "split-right", "--env", "keen-coral"],
            Reply::ok("split right in keen-coral"),
        );
        assert!(matches!(cli, Cli::Exit(0)));
        let [req] = &sent[..] else {
            panic!("sent {sent:?}");
        };
        assert_eq!(req.cmd, "action");
        // The session these tests run in, if any.
        assert_eq!(req.args, Vec::from_iter(own_session()));
        assert_eq!(
            req.action,
            Some(ActionRequest {
                name: "split-right".into(),
                args: Vec::new(),
                env: Some("keen-coral".into()),
            })
        );
        // Mistakes in the name or the arguments never reach it.
        for args in [
            &["action", "run", "spilt-right"][..],
            &["action", "run", "split-right", "--bogus", "x"],
            &["action", "run", "select-tab", "--n"],
        ] {
            let (cli, sent) = cli_against(args, Reply::ok(""));
            assert!(matches!(cli, Cli::Exit(2)), "{args:?}");
            assert!(sent.is_empty(), "{args:?}");
        }
    }

    #[test]
    fn a_refused_action_exits_with_its_codes_exit_code() {
        let message = "quit needs a person's approval: a person can do it in the Arakun window";
        let (cli, _) = cli_against(
            &["action", "run", "quit"],
            refused("needs-approval", message),
        );
        assert!(matches!(cli, Cli::Exit(3)));
        let asked = ActionRequest {
            name: "quit".into(),
            args: Vec::new(),
            env: None,
        };
        let said = action_said(&refused("needs-approval", message), &asked, false);
        assert_eq!(said.err, format!("arakun: {message}\n"));
        assert_eq!(said.out, "");
        for (code, exit) in [
            ("needs-approval", 3),
            ("declined", 3),
            ("timed-out", 3),
            ("unknown-action", 2),
            ("bad-argument", 2),
            ("not-found", 1),
            ("not-now", 1),
        ] {
            assert_eq!(
                action_said(&refused(code, "why"), &asked, false).exit,
                exit,
                "{code}"
            );
        }
    }

    #[test]
    fn a_misspelled_action_suggests_the_closest_before_the_window() {
        let Err(Stop::Message(m)) = action(&["run", "spilt-right"]) else {
            panic!("spilt-right went through");
        };
        assert!(
            m.contains("`spilt-right`") && m.contains("split-right"),
            "{m}"
        );
    }

    #[test]
    fn action_run_json_keeps_its_keys_and_codes_in_english() {
        let asked = ActionRequest {
            name: "split-right".into(),
            args: Vec::new(),
            env: Some("keen-coral".into()),
        };
        let ok = Reply {
            data: Some(Box::new(serde_json::json!({
                "action": "split-right",
                "env": "/p/keen-coral",
            }))),
            ..Reply::ok("split right in keen-coral")
        };
        let said = action_said(&ok, &asked, true);
        assert_eq!(said.exit, 0);
        let got: serde_json::Value = serde_json::from_str(&said.out).unwrap();
        assert_eq!(
            got,
            serde_json::json!({
                "ok": true,
                "action": "split-right",
                "env": "/p/keen-coral",
                "message": "split right in keen-coral",
            })
        );
        let said = action_said(&refused("not-now", "nothing to swap"), &asked, true);
        assert_eq!(said.exit, 1);
        assert_eq!(said.err, "");
        let got: serde_json::Value = serde_json::from_str(&said.out).unwrap();
        assert_eq!(
            got,
            serde_json::json!({
                "ok": false,
                "action": "split-right",
                "env": "keen-coral",
                "code": "not-now",
                "message": "nothing to swap",
            })
        );
    }

    #[test]
    fn an_older_window_says_to_restart() {
        let asked = ActionRequest {
            name: "split-right".into(),
            args: Vec::new(),
            env: None,
        };
        // What a window from before `arakun action` answers.
        let old = Reply::err("unknown command `action` (see arakun help)");
        let said = action_said(&old, &asked, false);
        assert_eq!(said.exit, 1);
        assert!(said.err.contains("arakun restart"), "{}", said.err);
        let (cli, _) = cli_against(&["action", "run", "split-right"], old);
        assert!(matches!(cli, Cli::Exit(1)));
    }

    #[test]
    fn quit_still_quits_without_an_action() {
        let (cli, sent) = cli_against(&["quit"], Reply::ok(""));
        assert!(matches!(cli, Cli::Exit(0)));
        let [req] = &sent[..] else {
            panic!("sent {sent:?}");
        };
        assert_eq!((req.cmd.as_str(), req.args.len()), ("quit", 0));
        assert_eq!(req.action, None);
    }

    #[test]
    fn an_action_waits_past_a_persons_five_minutes() {
        let req = |cmd: &str| Request {
            cmd: cmd.into(),
            args: Vec::new(),
            cwd: "/".into(),
            side: false,
            action: None,
            sandboxed: false,
            held: Vec::new(),
        };
        assert!(reply_wait(&req("action")) > Duration::from_secs(300));
        assert_eq!(reply_wait(&req("ls")), Duration::from_secs(90));
        assert_eq!(reply_wait(&req("browse")), Duration::from_secs(90));
    }

    #[test]
    fn action_ls_lists_every_action_without_a_window() {
        let got: Vec<serde_json::Value> = serde_json::from_str(&action_list(&[], true)).unwrap();
        assert_eq!(got.len(), crate::actions::ACTIONS.len());
        for (entry, def) in got.iter().zip(crate::actions::ACTIONS) {
            assert_eq!(entry["name"], def.name);
            assert_eq!(entry["class"], def.class.id());
            assert_eq!(entry["scope"], def.scope.id());
            assert!(!entry["about"].as_str().unwrap().is_empty());
            assert_eq!(entry["args"].as_array().unwrap().len(), def.args.len());
            assert_eq!(
                entry.get("mac_only").is_some(),
                def.mac_only,
                "{}",
                def.name
            );
        }
        let select = got.iter().find(|e| e["name"] == "select-tab").unwrap();
        assert_eq!(
            select["args"],
            serde_json::json!([{"name": "n", "kind": "number", "required": true}])
        );
        let text = action_list(&strings(&["split"]), false);
        assert!(text.lines().count() >= 2, "{text}");
        assert!(
            text.lines().all(|l| l.to_lowercase().contains("split")),
            "{text}"
        );
        assert!(text.contains("split-right"));
        assert!(action_list(&strings(&["select-tab"]), false).contains("--n <1-9>"));
        assert_eq!(action_list(&strings(&["zzzz-nothing"]), false), "");
        assert!(matches!(
            cli_against(&["action", "ls", "--json"], Reply::ok("")),
            (Cli::Exit(0), sent) if sent.is_empty()
        ));
    }

    #[test]
    fn help_on_action_prints_its_usage() {
        for args in [
            &["action", "--help"][..],
            &["action", "run", "--help"],
            &["action", "ls", "-h"],
            &["action", "run", "split-right", "--help"],
        ] {
            let (cli, sent) = cli_against(args, Reply::ok(""));
            assert!(matches!(cli, Cli::Exit(0)), "{args:?}");
            assert!(sent.is_empty(), "{args:?}");
        }
        assert!(matches!(
            cli_against(&["action"], Reply::ok("")).0,
            Cli::Exit(2)
        ));
    }

    #[test]
    fn json_shape_of_actions() {
        use crate::actions::Refusal;
        let list = serde_json::from_str(&action_list(&[], true)).unwrap();
        Shape::new("arakun action ls --json", [list])
            .words(&["[].args[].kind", "[].class", "[].scope"])
            .check();

        let asked = ActionRequest {
            name: "split-right".into(),
            args: Vec::new(),
            env: None,
        };
        let done = Reply {
            data: Some(Box::new(serde_json::json!({
                "action": "split-right", "env": "/p/keen-coral", "result": {"tab": 3},
            }))),
            ..Reply::ok("split right in keen-coral")
        };
        let refusals = [
            Refusal::UnknownAction {
                name: "spilt-right".into(),
                suggest: Vec::new(),
            },
            Refusal::BadArgument("no".into()),
            Refusal::NotFound("no".into()),
            Refusal::NotNow("no".into()),
            Refusal::NeedsApproval("no".into()),
            Refusal::Declined,
            Refusal::TimedOut,
        ];
        let replies = refusals
            .iter()
            .map(|r| refused(r.code(), &r.to_string()))
            .chain([done]);
        let said = replies
            .map(|reply| serde_json::from_str(&action_said(&reply, &asked, true).out).unwrap());
        Shape::new("arakun action run --json", said)
            .words(&["code"])
            .any(&["result"])
            .check();
    }

    #[test]
    fn json_shape_of_clean() {
        use crate::cleanup::cli::{Answer, Asked};
        use crate::cleanup::report::{Ended, Group, Kind, Outcome, Report, Row};
        let row = |group, kind, known: bool| Row {
            group,
            kind,
            project: "arakun".into(),
            repo: "/code".into(),
            path: "/envs/env-a".into(),
            branch: known.then(|| "feat/a".into()),
            size: 5000,
            build_output: 0,
            unused_days: known.then_some(1),
            reason: "Pull request merged.".into(),
            picked: true,
        };
        let rows = || {
            vec![
                row(Group::Remove, Kind::Environment, true),
                row(Group::BuildOutput, Kind::MainCheckout, true),
                row(Group::Kept, Kind::LeftoverFolder, false),
            ]
        };
        let ends = [
            Ended::Done {
                freed: 5000,
                branch_deleted: true,
            },
            Ended::NotDone {
                why: "It is on screen.".into(),
            },
            Ended::NotDone {
                why: "It is on screen.".into(),
            },
        ];
        let results = rows().into_iter().zip(ends);
        let results = results.map(|(row, ended)| Outcome { row, ended }).collect();
        let asked = Asked {
            json: true,
            ..Asked::default()
        };
        let said = [None, Some(results)].map(|results| {
            let answer = Answer::new(Report { rows: rows() }, results);
            let reply = Reply {
                data: Some(Box::new(serde_json::to_value(answer).unwrap())),
                ..Reply::ok("")
            };
            serde_json::from_str(&clean_said(&reply, &asked).out).unwrap()
        });
        Shape::new("arakun clean --json", said)
            .words(&[
                "results[].group",
                "results[].kind",
                "results[].result",
                "rows[].group",
                "rows[].kind",
            ])
            .check();
    }

    #[test]
    fn json_shape_of_pending() {
        use crate::headless::{Answer, Pending, policy::Level};
        let call = |level, answer: Option<Answer>| Pending {
            req_id: "r1".into(),
            session: "1a2b".into(),
            tool: "execute".into(),
            title: "git push".into(),
            command: answer.map(|_| "git push".into()),
            args: serde_json::json!({"command": "git push"}),
            level,
            why: "it leaves this computer".into(),
            summary: "Push the branch".into(),
            phrase: "confirm: push".into(),
            created: 1,
            expires: 2,
            answer,
            note: None,
        };
        let window = pending_item("1a2b", "r1", "Fix it", "Run git push", "/p");
        let items = pending_json(
            vec![
                call(Level::Confirm, None),
                call(Level::Always, Some(Answer::Approved)),
                call(Level::Always, Some(Answer::Denied)),
            ],
            &serde_json::json!([window]).to_string(),
        );
        assert_eq!(items.len(), 4);
        Shape::new("arakun agent pending --json", [items.into()])
            .words(&["[].answer", "[].level", "[].source"])
            .any(&["[].args"])
            .check();
    }

    const DOC_BEGIN: &str = "<!-- cli: begin; written from core/src/cli.rs -->\n";
    const DOC_END: &str = "<!-- cli: end -->\n";

    /// Run with `ARAKUN_BLESS=1` to write `arakun help` into the docs. Only the
    /// commands every build has: the private features' are left out.
    #[test]
    fn the_docs_list_every_command() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/cli.md");
        // A Windows checkout has CRLF (Git's core.autocrlf); the section is LF.
        let doc = std::fs::read_to_string(&path)
            .unwrap()
            .replace("\r\n", "\n");
        let start = doc
            .find(DOC_BEGIN)
            .expect("docs/cli.md has no cli: begin marker");
        let end = doc[start..]
            .find(DOC_END)
            .expect("docs/cli.md has no cli: end marker")
            + start
            + DOC_END.len();
        let want = format!(
            "{DOC_BEGIN}\n```text\n{}```\n\n{DOC_END}",
            help_with(false, "")
        );
        if doc[start..end] == want {
            return;
        }
        if crate::env_flag::on("ARAKUN_BLESS") {
            std::fs::write(&path, format!("{}{want}{}", &doc[..start], &doc[end..])).unwrap();
            return;
        }
        panic!(
            "the commands in docs/cli.md are not `arakun help`; \
             write them with `ARAKUN_BLESS=1 cargo test --no-default-features control`"
        );
    }
}
