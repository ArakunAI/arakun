//! The PTY + emulator half of a terminal: owns alacritty's `Term` and its I/O thread.
//!
//! Backpressure: alacritty's reader thread parses PTY output straight into the grid.
//! It only ever tells the UI "something changed" through `Shared::dirty`; the first
//! wakeup after a frame sends one message, every later one is dropped until the view
//! paints again and clears the flag. So `yes` costs the UI at most one notify per
//! frame, and a terminal that is not being painted costs nothing at all.

use std::borrow::Cow;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use alacritty_terminal::event::{Event as AlacEvent, EventListener, WindowSize};
use alacritty_terminal::event_loop::{EventLoop, EventLoopSender, Msg};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Boundary, Column, Direction, Line, Point as AlacPoint, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::search::{Match, RegexSearch};
use alacritty_terminal::term::{ClipboardType, Config, Term, TermMode};
use alacritty_terminal::tty;
use alacritty_terminal::vte::ansi::{CursorShape, CursorStyle, Processor, Rgb};
use futures::StreamExt as _;
use futures::channel::mpsc;
use gpui::{
    App, AppContext as _, ClipboardItem, Context, Entity, EventEmitter, SharedString, Task,
};

use super::colors;
use super::osc::{self, Osc, Records, Scanner};

pub type AlacTerm = Term<Listener>;

/// Lines kept above the screen.
const SCROLLBACK: usize = 5_000;

#[cfg(unix)]
/// How long what runs in a closed terminal gets to exit after each signal.
const HANGUP_GRACE: Duration = Duration::from_secs(2);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TerminalEvent {
    /// `title()` changed (OSC 0/2 or the foreground process).
    TitleChanged,
    /// The child exited; `has_exited()` has the code.
    Exited,
    Bell,
    /// New output. Sent at most once per painted frame, and once in total while the
    /// terminal is not painted, so it doubles as an "unseen output" signal.
    Activity,
    /// `program_status()` changed (OSC 7501 or OSC 9;4).
    ProgramStatus,
    /// The program asked for a notification (OSC 9 or OSC 777).
    Notice {
        title: Option<String>,
        body: String,
    },
}

/// What a terminal whose shell runs on a server sends there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RemoteOut {
    Input(Vec<u8>),
    Resize {
        cols: u16,
        rows: u16,
    },
    /// The tab closed: the server hangs the shell up.
    Close,
}

/// Where a server's terminal sends what it has to say. Called from any thread.
pub type RemoteSink = Arc<dyn Fn(RemoteOut) + Send + Sync>;

/// A terminal on a server: no PTY here, its output arrives through [`Terminal::feed`].
struct Remote {
    parser: Processor,
    scanner: Scanner,
    /// The offset in the server's output just past what was drawn.
    next: u64,
}

/// State the I/O thread and the UI share without taking the terminal lock.
struct Shared {
    /// A wakeup is pending or the latest output has not been painted yet.
    dirty: AtomicBool,
    title_pending: AtomicBool,
    bell_pending: AtomicBool,
    title: Mutex<Option<String>>,
    program_pending: AtomicBool,
    program: Mutex<Program>,
    window_size: Mutex<WindowSize>,
    /// Replies that wait for a color, with those asked for after it. Never
    /// take the terminal lock while holding this one.
    replies: Mutex<VecDeque<Reply>>,
    sender: OnceLock<EventLoopSender>,
    /// Set instead of `sender` for a terminal on a server.
    remote: OnceLock<RemoteSink>,
}

/// An answer to a program that asked the terminal something.
enum Reply {
    /// The color at this index, which only the grid knows, and how to say it.
    Color(usize, Arc<dyn Fn(Rgb) -> String + Send + Sync>),
    Bytes(Cow<'static, [u8]>),
}

/// What the programs in a terminal said about themselves, for the UI to read.
#[derive(Default)]
struct Program {
    records: Records,
    notices: Vec<(Option<String>, String)>,
    /// The foreground process group while a record was working or blocked.
    /// When another one takes the terminal (the shell's prompt after the
    /// program exits, crashes or is stopped with Ctrl+Z), those records end:
    /// no shell Arakun starts sends OSC 133;A to say so. Unix only: ConPTY and
    /// a server's terminal have no process group to ask, and there they end
    /// with the next OSC 133;A, a report, or the shell.
    #[cfg(unix)]
    foreground: Option<i32>,
}

#[cfg(unix)]
impl Program {
    /// `pgrp` holds the terminal now. True when that ended live records.
    fn foreground_is(&mut self, pgrp: i32) -> bool {
        if !self.records.live() {
            self.foreground = None;
            return false;
        }
        match self.foreground {
            Some(had) if had != pgrp => {
                self.foreground = None;
                self.records.settle()
            }
            Some(_) => false,
            None => {
                self.foreground = Some(pgrp);
                false
            }
        }
    }
}

/// Notices kept for the UI at once; a program that sends more is cut short.
const MAX_NOTICES: usize = 8;

impl Shared {
    /// Takes in what [`Scanner`] found. True when the UI has something new to read.
    fn program_said(&self, found: impl IntoIterator<Item = Osc>) -> bool {
        let mut program = self.program.lock().unwrap();
        let mut changed = false;
        for osc in found {
            changed |= match osc {
                Osc::StatusQuery => {
                    // Answered to anything that asks, as a terminal answers
                    // CSI c: the reply is fixed and says only that the protocol
                    // is understood, so a `cat` of a file that holds the query
                    // types nothing that could run.
                    self.reply(Cow::Borrowed(osc::STATUS_REPLY));
                    false
                }
                Osc::Status(report) => program.records.apply(report),
                Osc::Progress(progress) => program.records.progress(progress),
                Osc::Prompt => program.records.settle(),
                Osc::Notify { title, body } => {
                    let room = program.notices.len() < MAX_NOTICES;
                    if room {
                        program.notices.push((title, body));
                    }
                    room
                }
            };
        }
        changed
    }

    /// Answers a program, after the replies that still wait for a color.
    /// Programs count on the order: `gh` asks for the background and then for
    /// the cursor, and stops listening when the cursor comes first. The color
    /// would then land in its next prompt as if it was typed.
    fn reply(&self, bytes: Cow<'static, [u8]>) {
        let mut replies = self.replies.lock().unwrap();
        if replies.is_empty() {
            self.write(bytes);
        } else {
            replies.push_back(Reply::Bytes(bytes));
        }
    }

    /// Sends the replies that waited, now that `term` can tell its colors.
    fn answer<T>(&self, term: &Term<T>) {
        // Locked until all are written, so a newer reply cannot pass them.
        let mut replies = self.replies.lock().unwrap();
        for reply in replies.drain(..) {
            self.write(match reply {
                Reply::Bytes(bytes) => bytes,
                Reply::Color(index, format) => {
                    let rgb = term.colors()[index].unwrap_or_else(|| colors::default_rgb(index));
                    Cow::Owned(format(rgb).into_bytes())
                }
            });
        }
    }

    fn write(&self, bytes: Cow<'static, [u8]>) {
        if bytes.is_empty() {
            return;
        }
        if let Some(sender) = self.sender.get() {
            let _ = sender.send(Msg::Input(bytes));
        } else if let Some(sink) = self.remote.get() {
            sink(RemoteOut::Input(bytes.into_owned()));
        }
    }
}

/// What the I/O thread tells the UI.
enum Inbound {
    Alac(AlacEvent),
    /// [`Shared::program`] has news.
    Program,
    /// [`Shared::replies`] wait for a color.
    Replies,
}

/// Runs on alacritty's reader thread, while it holds the terminal lock.
#[derive(Clone)]
pub struct Listener {
    shared: Arc<Shared>,
    tx: mpsc::UnboundedSender<Inbound>,
}

impl Listener {
    fn send(&self, event: AlacEvent) {
        let _ = self.tx.unbounded_send(Inbound::Alac(event));
    }
}

impl EventListener for Listener {
    fn send_event(&self, event: AlacEvent) {
        let flag = |f: &AtomicBool| !f.swap(true, Ordering::AcqRel);
        match event {
            AlacEvent::Wakeup => {
                if flag(&self.shared.dirty) {
                    self.send(AlacEvent::Wakeup);
                }
            }
            AlacEvent::PtyWrite(text) => self.shared.reply(Cow::Owned(text.into_bytes())),
            AlacEvent::TextAreaSizeRequest(format) => {
                let size = *self.shared.window_size.lock().unwrap();
                self.shared.reply(Cow::Owned(format(size).into_bytes()));
            }
            AlacEvent::ColorRequest(index, format) => {
                // The colors are behind the terminal lock, held right now.
                let mut replies = self.shared.replies.lock().unwrap();
                if replies.is_empty() {
                    let _ = self.tx.unbounded_send(Inbound::Replies);
                }
                replies.push_back(Reply::Color(index, format));
            }
            AlacEvent::Title(title) => {
                *self.shared.title.lock().unwrap() = Some(title);
                if flag(&self.shared.title_pending) {
                    self.send(AlacEvent::ResetTitle);
                }
            }
            AlacEvent::ResetTitle => {
                *self.shared.title.lock().unwrap() = None;
                if flag(&self.shared.title_pending) {
                    self.send(AlacEvent::ResetTitle);
                }
            }
            AlacEvent::Bell => {
                if flag(&self.shared.bell_pending) {
                    self.send(AlacEvent::Bell);
                }
            }
            AlacEvent::MouseCursorDirty | AlacEvent::CursorBlinkingChange => {}
            other => self.send(other),
        }
    }
}

/// alacritty's PTY, whose output passes through a [`Scanner`] on its way to the
/// parser, which drops the sequences the scanner looks for.
struct Tapped {
    pty: tty::Pty,
    scanner: Scanner,
    found: Vec<Osc>,
    listener: Listener,
}

impl std::io::Read for Tapped {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        use alacritty_terminal::tty::EventedReadWrite as _;
        let read = self.pty.reader().read(buf)?;
        self.scanner.scan(&buf[..read], &mut self.found);
        let shared = &self.listener.shared;
        if !self.found.is_empty()
            && shared.program_said(self.found.drain(..))
            && !shared.program_pending.swap(true, Ordering::AcqRel)
        {
            let _ = self.listener.tx.unbounded_send(Inbound::Program);
        }
        Ok(read)
    }
}

impl alacritty_terminal::tty::EventedReadWrite for Tapped {
    type Reader = Self;
    type Writer = <tty::Pty as alacritty_terminal::tty::EventedReadWrite>::Writer;

    unsafe fn register(
        &mut self,
        poller: &Arc<polling::Poller>,
        event: polling::Event,
        mode: polling::PollMode,
    ) -> std::io::Result<()> {
        // SAFETY: the caller's promise about the sources holds for the PTY's own.
        unsafe { self.pty.register(poller, event, mode) }
    }

    fn reregister(
        &mut self,
        poller: &Arc<polling::Poller>,
        event: polling::Event,
        mode: polling::PollMode,
    ) -> std::io::Result<()> {
        self.pty.reregister(poller, event, mode)
    }

    fn deregister(&mut self, poller: &Arc<polling::Poller>) -> std::io::Result<()> {
        self.pty.deregister(poller)
    }

    fn reader(&mut self) -> &mut Self {
        self
    }

    fn writer(&mut self) -> &mut Self::Writer {
        self.pty.writer()
    }
}

impl alacritty_terminal::tty::EventedPty for Tapped {
    fn next_child_event(&mut self) -> Option<alacritty_terminal::tty::ChildEvent> {
        self.pty.next_child_event()
    }
}

impl alacritty_terminal::event::OnResize for Tapped {
    fn on_resize(&mut self, size: WindowSize) {
        self.pty.on_resize(size);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct GridSize {
    columns: usize,
    lines: usize,
}

impl Dimensions for GridSize {
    fn total_lines(&self) -> usize {
        self.lines
    }
    fn screen_lines(&self) -> usize {
        self.lines
    }
    fn columns(&self) -> usize {
        self.columns
    }
}

pub struct Terminal {
    term: Arc<FairMutex<AlacTerm>>,
    shared: Arc<Shared>,
    pid: u32,
    /// For the foreground process group, which only Unix PTYs have.
    #[cfg(unix)]
    pty_fd: i32,
    program: String,
    cwd: PathBuf,
    osc_title: Option<String>,
    process_name: Option<String>,
    process_checked: Option<Instant>,
    exit_code: Option<i32>,
    /// The exit code of the command a server's terminal ran for an automation.
    command_code: Option<i32>,
    size: WindowSize,
    hung_up: AtomicBool,
    /// The person typed or pasted into it. One that ends before that ended
    /// on its own, and stays on screen to say how.
    typed: AtomicBool,
    /// Set for a terminal whose shell runs on a server.
    remote: Option<Remote>,
    /// What [`Program::records`] last said, as the UI shows it.
    program_status: Option<osc::Record>,
    _events: Task<()>,
}

impl EventEmitter<TerminalEvent> for Terminal {}

struct Spawned {
    term: Arc<FairMutex<AlacTerm>>,
    shared: Arc<Shared>,
    rx: mpsc::UnboundedReceiver<Inbound>,
    pid: u32,
    #[cfg(unix)]
    pty_fd: i32,
    program: String,
    cwd: PathBuf,
    size: WindowSize,
}

/// The size a terminal starts at, until its view lays it out.
const START_SIZE: WindowSize = WindowSize {
    num_lines: 24,
    num_cols: 80,
    cell_width: 8,
    cell_height: 17,
};

type Emulator = (
    Arc<FairMutex<AlacTerm>>,
    Arc<Shared>,
    mpsc::UnboundedReceiver<Inbound>,
    Listener,
);

/// The grid and what its listener tells, without anything feeding it yet.
fn emulator(size: WindowSize) -> Emulator {
    let shared = Arc::new(Shared {
        dirty: AtomicBool::new(false),
        title_pending: AtomicBool::new(false),
        bell_pending: AtomicBool::new(false),
        title: Mutex::new(None),
        program_pending: AtomicBool::new(false),
        program: Mutex::default(),
        window_size: Mutex::new(size),
        replies: Mutex::default(),
        sender: OnceLock::new(),
        remote: OnceLock::new(),
    });
    let (tx, rx) = mpsc::unbounded();
    let listener = Listener {
        shared: shared.clone(),
        tx,
    };

    let config = Config {
        scrolling_history: SCROLLBACK,
        default_cursor_style: CursorStyle {
            shape: CursorShape::Beam,
            blinking: true,
        },
        kitty_keyboard: false,
        ..Config::default()
    };
    let grid = GridSize {
        columns: size.num_cols as usize,
        lines: size.num_lines as usize,
    };
    let term = Arc::new(FairMutex::new(Term::new(config, &grid, listener.clone())));
    (term, shared, rx, listener)
}

fn spawn_pty(
    cwd: PathBuf,
    shell_command: Option<Vec<String>>,
    extra_env: Vec<(String, String)>,
) -> anyhow::Result<Spawned> {
    let (program, args) = match shell_command {
        Some(mut cmd) if !cmd.is_empty() => {
            let program = cmd.remove(0);
            (program, cmd)
        }
        _ => {
            let mut shell = crate::platform::default_shell();
            let program = shell.remove(0);
            (program, shell)
        }
    };

    let env = [
        ("TERM", "xterm-256color"),
        ("COLORTERM", "truecolor"),
        ("TERM_PROGRAM", "arakun"),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .chain(extra_env)
    .collect();
    let options = tty::Options {
        shell: Some(tty::Shell::new(program.clone(), args)),
        working_directory: Some(cwd.clone()),
        drain_on_exit: true,
        env,
        // C runtime quoting, which PowerShell and everything else parse back intact.
        #[cfg(windows)]
        escape_args: true,
    };

    let size = START_SIZE;
    let pty = tty::new(&options, size, 0)?;
    #[cfg(unix)]
    let (pid, pty_fd) = {
        use std::os::fd::AsRawFd as _;
        (pty.child().id(), pty.file().as_raw_fd())
    };
    #[cfg(windows)]
    let pid = pty.child_watcher().pid().map_or(0, |p| p.get());

    let (term, shared, rx, listener) = emulator(size);
    let pty = Tapped {
        pty,
        scanner: Scanner::default(),
        found: Vec::new(),
        listener: listener.clone(),
    };
    let event_loop = EventLoop::new(term.clone(), listener, pty, true, false)?;
    let _ = shared.sender.set(event_loop.channel());
    event_loop.spawn();

    Ok(Spawned {
        term,
        shared,
        rx,
        pid,
        #[cfg(unix)]
        pty_fd,
        program,
        cwd,
        size,
    })
}

impl Terminal {
    /// Spawns `shell_command` (or the user's login shell) in a new PTY at `cwd`.
    pub fn new(
        cwd: PathBuf,
        shell_command: Option<Vec<String>>,
        cx: &mut Context<Terminal>,
    ) -> anyhow::Result<Terminal> {
        Ok(Self::from_spawned(
            spawn_pty(cwd, shell_command, Vec::new())?,
            cx,
        ))
    }

    /// `new` for callers outside an entity context: spawn errors come back before an
    /// entity exists, which `cx.new` can't express.
    pub fn spawn(
        cwd: PathBuf,
        shell_command: Option<Vec<String>>,
        cx: &mut App,
    ) -> anyhow::Result<Entity<Terminal>> {
        Self::spawn_with_env(cwd, shell_command, Vec::new(), cx)
    }

    /// [`Self::spawn`] with `env` set on top of Arakun's own environment.
    pub fn spawn_with_env(
        cwd: PathBuf,
        shell_command: Option<Vec<String>>,
        env: Vec<(String, String)>,
        cx: &mut App,
    ) -> anyhow::Result<Entity<Terminal>> {
        let spawned = spawn_pty(cwd, shell_command, env)?;
        Ok(cx.new(|cx| Self::from_spawned(spawned, cx)))
    }

    /// A terminal whose shell runs on a server, in `cwd` there. Its output
    /// comes in through [`feed`](Self::feed); what is typed, its size and its
    /// closing go to `sink`.
    pub fn remote(cwd: PathBuf, sink: RemoteSink, cx: &mut App) -> Entity<Terminal> {
        let (term, shared, rx, _listener) = emulator(START_SIZE);
        let _ = shared.remote.set(sink);
        let spawned = Spawned {
            term,
            shared,
            rx,
            pid: 0,
            #[cfg(unix)]
            pty_fd: -1,
            program: String::new(),
            cwd,
            size: START_SIZE,
        };
        cx.new(|cx| {
            let mut terminal = Self::from_spawned(spawned, cx);
            terminal.remote = Some(Remote {
                parser: Processor::new(),
                scanner: Scanner::default(),
                next: 0,
            });
            terminal
        })
    }

    /// Output of a server's terminal, from offset `at` of all it printed.
    /// What was drawn already is skipped. Returns the offset drawn up to,
    /// which the server waits to hear before it sends much more.
    pub fn feed(&mut self, at: u64, bytes: &[u8], cx: &mut Context<Self>) -> u64 {
        let Some(remote) = &mut self.remote else {
            return 0;
        };
        let end = at + bytes.len() as u64;
        if end <= remote.next {
            return remote.next;
        }
        let skip = remote.next.saturating_sub(at) as usize;
        let mut found = Vec::new();
        remote.scanner.scan(&bytes[skip..], &mut found);
        {
            let mut term = self.term.lock();
            remote.parser.advance(&mut *term, &bytes[skip..]);
            // A synchronized update is not held across messages: the rest
            // of it may be a round trip away.
            if remote.parser.sync_bytes_count() > 0 {
                remote.parser.stop_sync(&mut *term);
            }
            self.shared.answer(&term);
        }
        remote.next = end;
        if self.shared.program_said(found) {
            self.take_program(cx);
        }
        if !self.shared.dirty.swap(true, Ordering::AcqRel) {
            cx.emit(TerminalEvent::Activity);
            cx.notify();
        }
        end
    }

    /// For a server's terminal, the offset of its output drawn up to: where
    /// to follow it from again after the connection dropped.
    pub fn remote_offset(&self) -> Option<u64> {
        self.remote.as_ref().map(|r| r.next)
    }

    /// A server's terminal ended, with its shell's exit code when it had one.
    pub fn remote_exited(&mut self, code: Option<i32>, cx: &mut Context<Self>) {
        self.set_exited(code.unwrap_or(-1), cx);
    }

    /// The command a server's terminal ran ended, with its exit code; the
    /// shell goes on.
    pub fn command_exited(&mut self, code: i32) {
        self.command_code = Some(code);
    }

    /// What [`Self::command_exited`] heard.
    pub fn command_code(&self) -> Option<i32> {
        self.command_code
    }

    fn from_spawned(spawned: Spawned, cx: &mut Context<Terminal>) -> Terminal {
        let Spawned {
            term,
            shared,
            mut rx,
            pid,
            #[cfg(unix)]
            pty_fd,
            program,
            cwd,
            size,
        } = spawned;
        let events = cx.spawn(async move |this, cx| {
            while let Some(first) = rx.next().await {
                let mut batch = vec![first];
                while let Ok(next) = rx.try_recv() {
                    batch.push(next);
                }
                let alive = this.update(cx, |this, cx| {
                    for event in batch {
                        match event {
                            Inbound::Alac(event) => this.handle_event(event, cx),
                            Inbound::Program => this.take_program(cx),
                            Inbound::Replies => this.shared.answer(&this.term.lock()),
                        }
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        });

        Terminal {
            term,
            shared,
            pid,
            #[cfg(unix)]
            pty_fd,
            program,
            cwd,
            osc_title: None,
            process_name: None,
            process_checked: None,
            exit_code: None,
            command_code: None,
            size,
            hung_up: AtomicBool::new(false),
            typed: AtomicBool::new(false),
            remote: None,
            program_status: None,
            _events: events,
        }
    }

    fn handle_event(&mut self, event: AlacEvent, cx: &mut Context<Self>) {
        match event {
            AlacEvent::Wakeup => {
                self.check_foreground(cx);
                self.refresh_process_name(cx);
                cx.emit(TerminalEvent::Activity);
                cx.notify();
            }
            AlacEvent::ResetTitle => {
                self.shared.title_pending.store(false, Ordering::Release);
                let title = self
                    .shared
                    .title
                    .lock()
                    .unwrap()
                    .clone()
                    .filter(|t| !t.trim().is_empty());
                if title != self.osc_title {
                    self.osc_title = title;
                    cx.emit(TerminalEvent::TitleChanged);
                    cx.notify();
                }
            }
            AlacEvent::Bell => {
                self.shared.bell_pending.store(false, Ordering::Release);
                cx.emit(TerminalEvent::Bell);
            }
            AlacEvent::ChildExit(status) => {
                #[cfg(unix)]
                let signal = {
                    use std::os::unix::process::ExitStatusExt as _;
                    status.signal().map(|s| 128 + s)
                };
                #[cfg(not(unix))]
                let signal = None;
                let code = status.code().or(signal).unwrap_or(-1);
                self.set_exited(code, cx);
            }
            AlacEvent::Exit => self.set_exited(0, cx),
            AlacEvent::ClipboardStore(ty, text) => {
                let item = ClipboardItem::new_string(text);
                match ty {
                    ClipboardType::Clipboard => {
                        cx.write_clipboard(gpui::ClipboardKind::Standard, item)
                    }
                    ClipboardType::Selection => crate::platform::write_primary(cx, item),
                }
            }
            _ => {}
        }
    }

    fn set_exited(&mut self, code: i32, cx: &mut Context<Self>) {
        if self.exit_code.is_none() {
            self.exit_code = Some(code);
            if !self.typed() {
                show_ended(&mut self.term.lock(), code);
            }
            self.process_name = None;
            if self.shared.program.lock().unwrap().records.settle() {
                self.take_program(cx);
            }
            cx.emit(TerminalEvent::Exited);
            cx.emit(TerminalEvent::TitleChanged);
            cx.notify();
        }
    }

    /// Reads what the I/O thread or [`Self::feed`] put in [`Shared::program`].
    fn take_program(&mut self, cx: &mut Context<Self>) {
        self.shared.program_pending.store(false, Ordering::Release);
        let (status, notices) = {
            let mut program = self.shared.program.lock().unwrap();
            (
                program.records.status(),
                std::mem::take(&mut program.notices),
            )
        };
        if status != self.program_status {
            self.program_status = status;
            cx.emit(TerminalEvent::ProgramStatus);
            cx.notify();
        }
        for (title, body) in notices {
            cx.emit(TerminalEvent::Notice { title, body });
        }
    }

    /// Ends the working and blocked records of a program that no longer holds
    /// the terminal. On every wakeup: tcgetpgrp is one cheap call.
    #[cfg(unix)]
    fn check_foreground(&mut self, cx: &mut Context<Self>) {
        if self.remote.is_some() || self.exit_code.is_some() {
            return;
        }
        // SAFETY: tcgetpgrp only reads the descriptor, which the PTY keeps open.
        let pgrp = unsafe { libc::tcgetpgrp(self.pty_fd) };
        if pgrp > 0 && self.shared.program.lock().unwrap().foreground_is(pgrp) {
            self.take_program(cx);
        }
    }

    #[cfg(not(unix))]
    fn check_foreground(&mut self, _cx: &mut Context<Self>) {}

    /// What the program running here last said about itself with OSC 7501 or
    /// OSC 9;4, if it said anything.
    pub fn program_status(&self) -> Option<&osc::Record> {
        self.program_status.as_ref()
    }

    /// Name of the foreground process (e.g. "cargo" while `cargo run` runs), checked at
    /// most twice a second and only when output arrives.
    fn refresh_process_name(&mut self, cx: &mut Context<Self>) {
        if self.exit_code.is_some()
            || self.remote.is_some()
            || self
                .process_checked
                .is_some_and(|t| t.elapsed() < Duration::from_millis(500))
        {
            return;
        }
        self.process_checked = Some(Instant::now());
        let name = self.foreground_name();
        if name != self.process_name {
            self.process_name = name;
            if self.osc_title.is_none() {
                cx.emit(TerminalEvent::TitleChanged);
            }
        }
    }

    #[cfg(unix)]
    fn foreground_name(&self) -> Option<String> {
        // SAFETY: tcgetpgrp only reads the descriptor, which the PTY keeps open.
        let pgrp = unsafe { libc::tcgetpgrp(self.pty_fd) };
        (pgrp > 0)
            .then(|| std::fs::read_to_string(format!("/proc/{pgrp}/comm")).ok())
            .flatten()
            .map(|s| s.trim().to_string())
    }

    /// ConPTY has no foreground process group to ask; the shell's own title (PowerShell
    /// sets one) or its name stands in.
    #[cfg(not(unix))]
    fn foreground_name(&self) -> Option<String> {
        None
    }

    /// OSC title, else the foreground process, else the program name.
    pub fn title(&self) -> SharedString {
        if let Some(title) = &self.osc_title {
            return title.clone().into();
        }
        if let Some(name) = &self.process_name {
            return name.clone().into();
        }
        basename(Path::new(&self.program))
            .or_else(|| basename(&self.cwd))
            .unwrap_or_else(|| "terminal".into())
    }

    pub fn cwd(&self) -> &Path {
        &self.cwd
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }

    pub fn has_exited(&self) -> Option<i32> {
        self.exit_code
    }

    /// The person typed or pasted into it.
    pub fn mark_typed(&self) {
        self.typed.store(true, Ordering::Release);
    }

    /// Whether the person typed or pasted into it, rather than only the app.
    pub fn typed(&self) -> bool {
        self.typed.load(Ordering::Acquire)
    }

    /// The shell runs something in the foreground: another process group than
    /// the shell's own holds the terminal. A command the terminal was opened
    /// with is the shell itself, so it does not count.
    #[cfg(unix)]
    pub fn runs_a_program(&self) -> bool {
        if self.remote.is_some() || self.exit_code.is_some() {
            return false;
        }
        // SAFETY: tcgetpgrp only reads the descriptor, which the PTY keeps open.
        let pgrp = unsafe { libc::tcgetpgrp(self.pty_fd) };
        pgrp > 0 && pgrp != self.pid as i32
    }

    /// ConPTY has no foreground process group to ask.
    #[cfg(not(unix))]
    pub fn runs_a_program(&self) -> bool {
        false
    }

    /// Raw bytes to the PTY (no bracketed paste, no scroll reset).
    pub fn write_input(&self, bytes: &[u8]) {
        self.shared.write(Cow::Owned(bytes.to_vec()));
    }

    /// Sends text the way a paste does: bracketed when the program asked for it,
    /// newlines as carriage returns otherwise.
    pub fn paste(&self, text: &str) {
        let bytes = if self.mode().contains(TermMode::BRACKETED_PASTE) {
            format!("\x1b[200~{}\x1b[201~", text.replace('\x1b', ""))
        } else {
            text.replace("\r\n", "\r").replace('\n', "\r")
        };
        self.scroll_to_bottom();
        self.write_input(bytes.as_bytes());
    }

    /// Hangs up the shell (SIGHUP, like closing a terminal window) and
    /// everything else still running in its session. Once the shell has
    /// exited on its own, what it left behind (`cmd & disown`) is left alone,
    /// as other terminals do.
    pub fn kill(&self) {
        // The server hangs it up, and lets go of it even once it exited.
        if let Some(sink) = self.shared.remote.get() {
            if !self.hung_up.swap(true, Ordering::AcqRel) {
                sink(RemoteOut::Close);
            }
            return;
        }
        if self.exit_code.is_none() && !self.hung_up.swap(true, Ordering::AcqRel) {
            #[cfg(unix)]
            {
                // SAFETY: plain signal delivery to the shell we started.
                unsafe {
                    libc::kill(self.pid as i32, libc::SIGHUP);
                }
                end_session(self.pid as i32, HANGUP_GRACE);
            }
            // ConPTY has no sessions; closing the console ends what is attached to it.
            #[cfg(windows)]
            crate::platform::hang_up(self.pid);
        }
    }

    pub fn mode(&self) -> TermMode {
        *self.term.lock().mode()
    }

    pub(crate) fn term(&self) -> &Arc<FairMutex<AlacTerm>> {
        &self.term
    }

    /// The view calls this right before it reads the grid for a frame.
    pub(crate) fn begin_frame(&self) {
        self.shared.dirty.store(false, Ordering::Release);
    }

    pub fn grid_size(&self) -> (usize, usize) {
        (self.size.num_cols as usize, self.size.num_lines as usize)
    }

    /// Resizes grid and PTY. `term` must be the locked terminal.
    pub(crate) fn resize_locked(
        &mut self,
        term: &mut AlacTerm,
        columns: usize,
        lines: usize,
        cell_width: f32,
        cell_height: f32,
    ) {
        let size = WindowSize {
            num_lines: lines.clamp(1, u16::MAX as usize) as u16,
            num_cols: columns.clamp(2, u16::MAX as usize) as u16,
            cell_width: cell_width.round() as u16,
            cell_height: cell_height.round() as u16,
        };
        if size.num_lines == self.size.num_lines
            && size.num_cols == self.size.num_cols
            && size.cell_width == self.size.cell_width
            && size.cell_height == self.size.cell_height
        {
            return;
        }
        let grid_changed =
            size.num_lines != self.size.num_lines || size.num_cols != self.size.num_cols;
        self.size = size;
        *self.shared.window_size.lock().unwrap() = size;
        if grid_changed {
            term.resize(GridSize {
                columns: size.num_cols as usize,
                lines: size.num_lines as usize,
            });
        }
        if let Some(sender) = self.shared.sender.get() {
            let _ = sender.send(Msg::Resize(size));
        } else if let Some(sink) = self.shared.remote.get()
            && grid_changed
        {
            sink(RemoteOut::Resize {
                cols: size.num_cols,
                rows: size.num_lines,
            });
        }
    }

    pub fn scroll(&self, scroll: Scroll) {
        self.term.lock().scroll_display(scroll);
    }

    pub fn scroll_to_bottom(&self) {
        let mut term = self.term.lock();
        if term.grid().display_offset() != 0 {
            term.scroll_display(Scroll::Bottom);
        }
    }

    pub fn display_offset(&self) -> usize {
        self.term.lock().grid().display_offset()
    }

    pub fn selection_text(&self) -> Option<String> {
        self.term
            .lock()
            .selection_to_string()
            .filter(|s| !s.is_empty())
    }

    pub fn clear_selection(&self) {
        self.term.lock().selection = None;
    }

    pub(crate) fn start_selection(&self, ty: SelectionType, point: AlacPoint, side: Side) {
        self.term.lock().selection = Some(Selection::new(ty, point, side));
    }

    pub(crate) fn update_selection(&self, point: AlacPoint, side: Side) {
        if let Some(selection) = self.term.lock().selection.as_mut() {
            selection.update(point, side);
        }
    }

    /// Text of the logical line (following wraps) around `point`, plus the column of
    /// `point` within it, used to find URLs under the mouse.
    pub(crate) fn line_around(&self, point: AlacPoint) -> (String, usize) {
        use alacritty_terminal::term::cell::Flags;
        let term = self.term.lock();
        let grid = term.grid();
        let top = grid.topmost_line();
        let bottom = grid.bottommost_line();
        let cols = grid.columns();
        let mut start = point.line;
        while start > top
            && grid[Line(start.0 - 1)][Column(cols - 1)]
                .flags
                .contains(Flags::WRAPLINE)
        {
            start -= 1;
        }
        let mut end = point.line;
        while end < bottom && grid[end][Column(cols - 1)].flags.contains(Flags::WRAPLINE) {
            end += 1;
        }
        let mut text = String::new();
        let mut index = 0;
        let mut line = start;
        while line <= end {
            for col in 0..cols {
                let cell = &grid[line][Column(col)];
                if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                    continue;
                }
                if line == point.line && col == point.column.0 {
                    index = text.chars().count();
                }
                text.push(cell.c);
            }
            line += 1;
        }
        (text, index)
    }

    /// Finds `query` as literal text (case-insensitive unless it has capitals)
    /// starting next to `after` (else from the bottom of the scrollback), going
    /// up (`older`) or down; wraps around. Selects the match and scrolls to it.
    pub fn find(&self, query: &str, after: Option<&Match>, older: bool) -> Option<Match> {
        find_in(&mut self.term.lock(), query, after, older)
    }

    /// The last `max_lines` lines of output (scrollback included), wrapped
    /// lines joined back, trailing blanks dropped.
    pub fn recent_text(&self, max_lines: usize) -> String {
        tail_text(&self.term.lock(), max_lines)
    }

    /// OSC 8 hyperlink at `point`, if any.
    pub(crate) fn hyperlink_at(&self, point: AlacPoint) -> Option<String> {
        let term = self.term.lock();
        let grid = term.grid();
        if point.line < grid.topmost_line() || point.line > grid.bottommost_line() {
            return None;
        }
        grid[point].hyperlink().map(|link| link.uri().to_string())
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        // The reader thread exits, drops the PTY (SIGHUP to the child) and reaps it.
        if let Some(sender) = self.shared.sender.get() {
            let _ = sender.send(Msg::Shutdown);
        }
        self.kill();
    }
}

#[cfg(unix)]
/// Ends what runs in a terminal's session (`sid`, its shell's pid). Closing
/// the PTY only hangs up the foreground job, so background jobs and programs
/// in their own process group (`timeout`, dev servers started with `&`)
/// would outlive the tab. Every member gets SIGHUP; whatever is still there
/// after `grace` and doesn't ignore SIGHUP (`nohup`) gets SIGTERM, then
/// SIGKILL. Programs that left the session (`setsid`, tmux) are not touched.
/// Runs on its own thread.
fn end_session(sid: i32, grace: Duration) {
    let _ = std::thread::Builder::new()
        .name("term-hangup".into())
        .spawn(move || hang_up(sid, grace));
}

#[cfg(unix)]
fn hang_up(sid: i32, grace: Duration) {
    for signal in [libc::SIGHUP, libc::SIGTERM, libc::SIGKILL] {
        let targets: Vec<i32> = session_members(sid)
            .into_iter()
            .filter(|&(_, ignores_hup)| signal == libc::SIGHUP || !ignores_hup)
            .map(|(pid, _)| pid)
            .collect();
        if targets.is_empty() {
            return;
        }
        for pid in targets {
            unsafe { libc::kill(pid, signal) };
        }
        if signal != libc::SIGKILL {
            std::thread::sleep(grace);
        }
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
/// Live processes of session `sid`, each with whether it ignores SIGHUP.
fn session_members(sid: i32) -> Vec<(i32, bool)> {
    let ours = std::process::id() as i32;
    let Ok(dir) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    dir.filter_map(|e| e.ok()?.file_name().to_str()?.parse::<i32>().ok())
        .filter(|&pid| pid != ours)
        .filter(|&pid| {
            let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
                return false;
            };
            // After the command name: state, ppid, pgrp, session.
            let fields: Vec<&str> = stat
                .rsplit_once(')')
                .map_or("", |(_, f)| f)
                .split_whitespace()
                .collect();
            fields.first().is_some_and(|&s| s != "Z")
                && fields.get(3).and_then(|s| s.parse().ok()) == Some(sid)
        })
        .map(|pid| (pid, ignores_hup(pid)))
        .collect()
}

#[cfg(all(unix, not(target_os = "macos")))]
fn ignores_hup(pid: i32) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/status"))
        .ok()
        .and_then(|s| {
            let mask = s.lines().find_map(|l| l.strip_prefix("SigIgn:"))?;
            u64::from_str_radix(mask.trim(), 16).ok()
        })
        .is_some_and(|mask| mask & (1 << (libc::SIGHUP - 1)) != 0)
}

// macOS has no /proc. The pids come from `proc_listallpids`, the session
// from `getsid`, and the state and ignored signals from
// `sysctl(KERN_PROC_PID)`; `proc_pidinfo` doesn't report ignored signals.
#[cfg(target_os = "macos")]
fn session_members(sid: i32) -> Vec<(i32, bool)> {
    let ours = std::process::id() as i32;
    // With no buffer it returns how many pids there are; ask for some extra
    // room in case processes start in between.
    let count = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
    if count <= 0 {
        return Vec::new();
    }
    let mut pids = vec![0i32; count as usize + 64];
    let bytes = (pids.len() * std::mem::size_of::<i32>()) as libc::c_int;
    let count = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), bytes) };
    pids.truncate(count.max(0) as usize);
    pids.into_iter()
        .filter(|&pid| pid > 0 && pid != ours && unsafe { libc::getsid(pid) } == sid)
        .filter_map(|pid| {
            let proc = extern_proc(pid)?;
            (u32::from(proc.p_stat) != libc::SZOMB).then(|| (pid, proc_ignores_hup(&proc)))
        })
        .collect()
}

// Only the tests ask about a single pid on macOS.
#[cfg(all(target_os = "macos", test))]
fn ignores_hup(pid: i32) -> bool {
    extern_proc(pid).is_some_and(|proc| proc_ignores_hup(&proc))
}

#[cfg(target_os = "macos")]
fn proc_ignores_hup(proc: &ExternProc) -> bool {
    proc.p_sigignore & (1 << (libc::SIGHUP - 1)) != 0
}

#[cfg(target_os = "macos")]
fn extern_proc(pid: i32) -> Option<ExternProc> {
    let mut mib = [libc::CTL_KERN, libc::KERN_PROC, libc::KERN_PROC_PID, pid];
    let mut info = std::mem::MaybeUninit::<KinfoProc>::zeroed();
    let mut len = std::mem::size_of::<KinfoProc>();
    let ok = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            mib.len() as u32,
            info.as_mut_ptr().cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    } == 0;
    // A pid that is gone succeeds with nothing written.
    (ok && len == std::mem::size_of::<KinfoProc>()).then(|| unsafe { info.assume_init() }.kp_proc)
}

// libc doesn't declare `struct kinfo_proc` for macOS. This copies
// `struct extern_proc` from <sys/proc.h> with pointers as `usize`, and keeps
// `struct eproc` as bytes since nothing here reads it. The sizes are those of
// the 64-bit SDK; the asserts catch a field out of place.
#[cfg(target_os = "macos")]
#[repr(C)]
#[derive(Clone, Copy)]
#[allow(dead_code)]
struct KinfoProc {
    kp_proc: ExternProc,
    kp_eproc: [u8; 352],
}

#[cfg(target_os = "macos")]
#[repr(C)]
#[derive(Clone, Copy)]
#[allow(dead_code)]
struct ExternProc {
    p_starttime: [u64; 2],
    p_vmspace: usize,
    p_sigacts: usize,
    p_flag: i32,
    p_stat: u8,
    p_pid: i32,
    p_oppid: i32,
    p_dupfd: i32,
    user_stack: usize,
    exit_thread: usize,
    p_debugger: i32,
    sigwait: i32,
    p_estcpu: u32,
    p_cpticks: i32,
    p_pctcpu: u32,
    p_wchan: usize,
    p_wmesg: usize,
    p_swtime: u32,
    p_slptime: u32,
    p_realtimer: [u64; 4],
    p_rtime: [u64; 2],
    p_uticks: u64,
    p_sticks: u64,
    p_iticks: u64,
    p_traceflag: i32,
    p_tracep: usize,
    p_siglist: i32,
    p_textvp: usize,
    p_holdcnt: i32,
    p_sigmask: u32,
    p_sigignore: u32,
    p_sigcatch: u32,
    p_priority: u8,
    p_usrpri: u8,
    p_nice: i8,
    p_comm: [u8; 17],
    p_pgrp: usize,
    p_addr: usize,
    p_xstat: u16,
    p_acflag: u16,
    p_ru: usize,
}

#[cfg(target_os = "macos")]
const _: () = {
    assert!(std::mem::size_of::<ExternProc>() == 296);
    assert!(std::mem::offset_of!(ExternProc, p_sigignore) == 232);
    assert!(std::mem::size_of::<KinfoProc>() == 648);
};

fn find_in<T: EventListener>(
    term: &mut Term<T>,
    query: &str,
    after: Option<&Match>,
    older: bool,
) -> Option<Match> {
    if query.is_empty() {
        return None;
    }
    let escaped: String = query
        .chars()
        .flat_map(|c| {
            let special = "\\.+*?()|[]{}^$#&-~".contains(c);
            special
                .then_some('\\')
                .into_iter()
                .chain(std::iter::once(c))
        })
        .collect();
    let mut regex = RegexSearch::new(&escaped).ok()?;
    let (direction, side) = if older {
        (Direction::Left, Side::Left)
    } else {
        (Direction::Right, Side::Right)
    };
    let origin = match after {
        Some(m) if older => m.start().sub(&*term, Boundary::Grid, 1),
        Some(m) => m.end().add(&*term, Boundary::Grid, 1),
        None => {
            let grid = term.grid();
            AlacPoint::new(grid.bottommost_line(), grid.last_column())
        }
    };
    let found = term.search_next(&mut regex, origin, direction, side, None)?;
    let mut selection = Selection::new(SelectionType::Simple, *found.start(), Side::Left);
    selection.update(*found.end(), Side::Right);
    term.selection = Some(selection);
    term.scroll_to_point(*found.start());
    Some(found)
}

fn tail_text<T>(term: &Term<T>, max_lines: usize) -> String {
    use alacritty_terminal::term::cell::Flags;
    let grid = term.grid();
    let cols = grid.columns();
    let mut lines: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut line = grid.topmost_line();
    while line <= grid.bottommost_line() {
        let row = &grid[line];
        for col in 0..cols {
            let cell = &row[Column(col)];
            if cell
                .flags
                .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
            {
                continue;
            }
            current.push(cell.c);
            if let Some(extra) = cell.zerowidth() {
                current.extend(extra);
            }
        }
        if !row[Column(cols - 1)].flags.contains(Flags::WRAPLINE) {
            lines.push(current.trim_end().to_string());
            current.clear();
        }
        line += 1;
    }
    if !current.is_empty() {
        lines.push(current.trim_end().to_string());
    }
    while lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }
    let start = lines.len().saturating_sub(max_lines);
    lines[start..].join("\n")
}

fn basename(path: &Path) -> Option<SharedString> {
    path.file_name()
        .map(|n| SharedString::from(n.to_string_lossy().into_owned()))
}

/// Writes how a shell ended under what it printed. -1 is a server's shell
/// that ended without a status.
fn show_ended<T: EventListener>(term: &mut Term<T>, code: i32) {
    let line = if code == -1 {
        crate::t!("terminal-ended-no-status")
    } else {
        crate::t!("terminal-ended", code = code)
    };
    let text = format!("\r\n\x1b[2m{line}\x1b[0m\r\n");
    let mut parser: Processor = Processor::new();
    parser.advance(term, text.as_bytes());
}

#[cfg(test)]
mod tests {
    use alacritty_terminal::event::VoidListener;
    use alacritty_terminal::term::test::TermSize;
    use alacritty_terminal::vte::ansi::Processor;

    use super::*;

    #[test]
    fn recent_text_joins_wrapped_lines() {
        let mut term = Term::new(Config::default(), &TermSize::new(10, 4), VoidListener);
        let mut parser: Processor = Processor::new();
        parser.advance(
            &mut term,
            b"one\r\ntwo\r\nthis line wraps around\r\nlast   \r\n",
        );
        assert_eq!(
            tail_text(&term, 100),
            "one\ntwo\nthis line wraps around\nlast"
        );
        assert_eq!(tail_text(&term, 2), "this line wraps around\nlast");
    }

    #[test]
    fn a_shell_that_ended_says_how_under_what_it_printed() {
        let mut term = Term::new(Config::default(), &TermSize::new(60, 6), VoidListener);
        let mut parser: Processor = Processor::new();
        parser.advance(&mut term, b"sudo: a terminal is required\r\n");
        show_ended(&mut term, 126);
        let text = tail_text(&term, 100);
        assert!(text.starts_with("sudo: a terminal is required"), "{text}");
        assert!(text.contains("126"), "{text}");

        // A server's terminal that ended without a status says so, not -1.
        let mut term = Term::new(Config::default(), &TermSize::new(60, 6), VoidListener);
        show_ended(&mut term, -1);
        let text = tail_text(&term, 100);
        assert!(!text.is_empty() && !text.contains("-1"), "{text}");
    }

    #[test]
    fn finds_literal_text() {
        let mut term = Term::new(Config::default(), &TermSize::new(20, 5), VoidListener);
        let mut parser: Processor = Processor::new();
        parser.advance(&mut term, b"a.b one\r\naxb two\r\na.b three");
        let first = find_in(&mut term, "a.b", None, true).unwrap();
        assert_eq!(first.start().line, Line(2));
        let second = find_in(&mut term, "a.b", Some(&first), true).unwrap();
        assert_eq!(second.start().line, Line(0));
        // Wraps around to the newest match again.
        let third = find_in(&mut term, "A.B", Some(&second), true);
        assert!(third.is_none(), "capitals make it case-sensitive");
        assert!(find_in(&mut term, "zzz", None, true).is_none());
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn hanging_up_ends_the_session_but_spares_nohup() {
        use std::os::unix::process::CommandExt as _;
        let dir = std::env::temp_dir().join(format!("arakun-hangup-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // A plain background job, one in its own process group that shrugs
        // off SIGHUP, and a nohup'd one.
        let script = "sleep 60 &\n\
             set -m; (trap : HUP; while :; do sleep 0.1; done) & set +m\n\
             nohup sleep 60 >/dev/null 2>&1 &\n\
             echo $! > nohup.pid\n\
             exec sleep 60";
        let mut cmd = std::process::Command::new("sh");
        cmd.args(["-c", script]).current_dir(&dir);
        unsafe {
            cmd.pre_exec(|| {
                libc::setsid();
                Ok(())
            });
        }
        let mut leader = cmd.spawn().unwrap();
        let sid = leader.id() as i32;
        // The pid lands in nohup.pid as soon as the shell forks, while the
        // child is still a plain copy of the shell; it only ignores SIGHUP
        // once `nohup` itself runs. Hanging up before that takes it along.
        let started = Instant::now();
        let spared = loop {
            let pid = std::fs::read_to_string(dir.join("nohup.pid"))
                .ok()
                .and_then(|s| s.trim().parse::<i32>().ok())
                .filter(|&pid| ignores_hup(pid));
            if let Some(pid) = pid {
                break pid;
            }
            assert!(
                started.elapsed() < Duration::from_secs(5),
                "nohup never came up: {:?}",
                session_members(sid)
            );
            std::thread::sleep(Duration::from_millis(20));
        };
        assert!(
            session_members(sid).len() >= 4,
            "{:?}",
            session_members(sid)
        );
        hang_up(sid, Duration::from_millis(300));
        let _ = leader.wait();
        // SIGKILL is delivered asynchronously; the last ones may need a moment
        // to leave /proc.
        let started = Instant::now();
        let left = loop {
            let left: Vec<i32> = session_members(sid).into_iter().map(|(p, _)| p).collect();
            if left == [spared] || started.elapsed() > Duration::from_secs(2) {
                break left;
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        assert_eq!(left, [spared]);
        unsafe { libc::kill(spared, libc::SIGKILL) };
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Waits for what the I/O thread of `spawned` says about its program.
    #[cfg(unix)]
    fn program_news(spawned: &mut Spawned) -> (Option<osc::Record>, Vec<(Option<String>, String)>) {
        let started = Instant::now();
        loop {
            while let Ok(event) = spawned.rx.try_recv() {
                if let Inbound::Program = event {
                    spawned
                        .shared
                        .program_pending
                        .store(false, Ordering::Release);
                    let mut program = spawned.shared.program.lock().unwrap();
                    return (
                        program.records.status(),
                        std::mem::take(&mut program.notices),
                    );
                }
            }
            assert!(started.elapsed() < Duration::from_secs(5), "no news");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_program_in_a_pty_reports_its_status() {
        let script = r"printf '\033]7501;state=blocked:kind=permission:app=test\033\\'; sleep 5";
        let mut spawned = spawn_pty(
            std::env::temp_dir(),
            Some(vec!["sh".into(), "-c".into(), script.into()]),
            Vec::new(),
        )
        .unwrap();
        let (status, _) = program_news(&mut spawned);
        let status = status.expect("a status");
        assert_eq!(status.state, Some(osc::State::Blocked));
        assert_eq!(status.kind, Some(osc::Kind::Permission));
        assert_eq!(status.app.as_deref(), Some("test"));
        unsafe { libc::kill(spawned.pid as i32, libc::SIGKILL) };
    }

    /// The probe is answered on the PTY, where the program reads it: here it
    /// sends what it read back as a notification.
    #[cfg(unix)]
    #[test]
    fn the_status_probe_is_answered_on_the_pty() {
        let script = r"stty raw -echo; printf '\033]7501;?\033\\'; r=$(dd bs=1 count=10 2>/dev/null | od -An -tx1 | tr -d ' \n'); printf '\033]9;%s\007' $r; sleep 5";
        let mut spawned = spawn_pty(
            std::env::temp_dir(),
            Some(vec!["sh".into(), "-c".into(), script.into()]),
            Vec::new(),
        )
        .unwrap();
        let (_, notices) = program_news(&mut spawned);
        let reply: String = osc::STATUS_REPLY
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert_eq!(notices, [(None, reply)]);
        unsafe { libc::kill(spawned.pid as i32, libc::SIGKILL) };
    }

    #[cfg(unix)]
    #[test]
    fn a_program_that_leaves_the_foreground_stops_working() {
        let mut program = Program::default();
        // Nothing live: nothing to watch.
        assert!(!program.foreground_is(10));
        assert_eq!(program.foreground, None);
        program.records.apply(osc::Report {
            id: String::new(),
            record: osc::Record {
                state: Some(osc::State::Blocked),
                ..osc::Record::default()
            },
        });
        assert!(!program.foreground_is(20));
        assert!(!program.foreground_is(20));
        // The shell took the terminal back.
        assert!(program.foreground_is(10));
        assert_eq!(program.records.status(), None);
        assert_eq!(program.foreground, None);
    }

    /// With job control the shell gives the program its own process group, and
    /// takes the terminal back when it ends.
    #[cfg(unix)]
    #[test]
    fn the_foreground_changes_when_a_job_ends() {
        let script = r"set -m; sh -c 'sleep 1'; set +m; sleep 10";
        let spawned = spawn_pty(
            std::env::temp_dir(),
            Some(vec!["sh".into(), "-c".into(), script.into()]),
            Vec::new(),
        )
        .unwrap();
        // The shell leads its session, so its process group is its pid.
        let shell = spawned.pid as i32;
        let (mut job, mut back) = (None, false);
        let started = Instant::now();
        while !back && started.elapsed() < Duration::from_secs(15) {
            let pgrp = unsafe { libc::tcgetpgrp(spawned.pty_fd) };
            if pgrp > 0 && pgrp != shell {
                job = Some(pgrp);
            }
            back = job.is_some() && pgrp == shell;
            std::thread::sleep(Duration::from_millis(10));
        }
        unsafe { libc::kill(-shell, libc::SIGKILL) };
        assert!(job.is_some(), "the job never held the terminal");
        assert!(back, "the shell never took it back");
    }

    /// Programs ask for a color and then for the cursor, and take a cursor
    /// that comes first to mean the terminal has no colors to tell (termenv,
    /// in `gh`). The color that comes after is then typed into their prompt.
    #[test]
    fn replies_go_out_in_the_order_they_were_asked_for() {
        let (term, shared, _rx, _) = emulator(START_SIZE);
        let sent = Arc::new(Mutex::new(Vec::new()));
        let sink = sent.clone();
        let _ = shared.remote.set(Arc::new(move |out| {
            if let RemoteOut::Input(bytes) = out {
                sink.lock().unwrap().extend(bytes);
            }
        }));
        let mut parser: Processor = Processor::new();
        let mut ask = |bytes: &[u8]| {
            let mut term = term.lock();
            parser.advance(&mut *term, bytes);
            shared.answer(&term);
            String::from_utf8(std::mem::take(&mut *sent.lock().unwrap())).unwrap()
        };

        let sent = ask(b"\x1b]11;?\x1b\\\x1b[6n");
        assert!(sent.starts_with("\x1b]11;rgb:"), "{sent:?}");
        assert!(sent.ends_with("\x1b[1;1R"), "{sent:?}");
        // Nothing waits any more, and a color the program set is the one told.
        assert_eq!(ask(b"\x1b[6n"), "\x1b[1;1R");
        assert_eq!(
            ask(b"\x1b]11;#102030\x1b\\\x1b]11;?\x1b\\"),
            "\x1b]11;rgb:1010/2020/3030\x1b\\"
        );
    }

    #[test]
    fn notices_past_the_limit_are_dropped() {
        let (_, shared, _, _) = emulator(START_SIZE);
        let notify = |body: &str| Osc::Notify {
            title: None,
            body: body.into(),
        };
        assert!(shared.program_said((0..MAX_NOTICES + 3).map(|i| notify(&i.to_string()))));
        assert!(!shared.program_said([notify("more")]));
        assert_eq!(shared.program.lock().unwrap().notices.len(), MAX_NOTICES);
    }
}
