//! The terminal dock: opening, focusing and closing terminals, and drawing it.

use super::island::Open;
use super::*;
use crate::island::AlertKind;
use crate::t;
use crate::ui::Type;

impl Shell {
    pub(super) fn toggle_dock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_dock(!self.dock_open, window, cx);
    }

    /// Sets the whole-UI zoom and relayouts the window at the new density.
    pub(super) fn zoom_to(&mut self, pct: u32, window: &mut Window, cx: &mut Context<Self>) {
        if pct == crate::ui_zoom::pct() {
            return;
        }
        crate::ui_zoom::set_pct(pct);
        // Deferred: the bounds observer (`track_window`) updates this Shell,
        // which is mid-update here, and GPUI aborts on the nested update.
        window.defer(cx, |window, cx| window.bounds_changed(cx));
        self.save(cx);
        cx.notify();
    }

    pub(super) fn set_dock(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.dock_open = open;
        if open && self.has_projects() {
            if self.env().terminals.is_empty() {
                self.new_terminal(window, cx);
            } else {
                self.focus_terminal(window, cx);
            }
        } else if self.has_projects() {
            self.focus_composer(window, cx);
        }
        self.save(cx);
        cx.notify();
    }

    /// A visible dock always has a shell in it.
    pub(super) fn ensure_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dock_open
            && self.has_projects()
            && self.env().terminals.is_empty()
            && !self.env().making
        {
            // A server that is away gets one once it is back and asked for.
            if let Some(remote) = &self.env().remote
                && !self.server_connected(&remote.server)
            {
                return;
            }
            self.spawn_terminal(false, window, cx);
        }
    }

    pub(super) fn new_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        crate::telemetry::count(crate::telemetry::Counter::TerminalOpened);
        self.spawn_terminal(true, window, cx);
    }

    pub(super) fn spawn_terminal(
        &mut self,
        focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.spawn_terminal_command(None, focus, window, cx);
    }

    /// A terminal in the visible environment, optionally running `command`
    /// instead of an interactive shell. With no project, `command` runs in a
    /// terminal of the home folder in the welcome's place: a sign-in needs
    /// no project.
    pub(super) fn spawn_terminal_command(
        &mut self,
        command: Option<Vec<String>>,
        focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.has_projects() {
            if let Some(command) = command {
                self.spawn_terminal_alone(command, window, cx);
            }
            return;
        }
        let cwd = self.env().path.clone();
        if let Some(machine) = self.env().remote.as_ref().map(|r| r.machine.clone()) {
            // A command is this machine's (a sign-in): it does not run there.
            if command.is_none() {
                self.spawn_server_terminal(&cwd, None, focus, window, cx);
            } else {
                let body = t!("dock-command-not-on-server", machine = &*machine);
                self.notify(
                    crate::island::AlertKind::Warning,
                    &t!("servers-term-failed"),
                    &body,
                    None,
                    cx,
                );
            }
            return;
        }
        self.spawn_terminal_in(&cwd, command, focus, window, cx);
    }

    /// Opens `kind`'s sign-in in a terminal. Claude Code's and Codex's CLIs
    /// come with their adapters, so before any session ran the adapter is
    /// installed first, off the main thread.
    pub(super) fn sign_in(
        &mut self,
        kind: crate::agent::AgentKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::island::AlertKind;
        let title = t!("dock-sign-in", agent = kind.label());
        let cmd = crate::agent::login_command(kind);
        let installs = matches!(
            kind,
            crate::agent::AgentKind::Claude | crate::agent::AgentKind::Codex
        );
        if cmd.is_some() || !installs {
            self.run_account_command(&title, kind, cmd, window, cx);
            return;
        }
        let what = match crate::agent::adapter_install(kind) {
            Some(plan) => t!(
                "dock-installing-npm",
                package = plan.package.to_string(),
                dir = plan.dir.display().to_string()
            ),
            None => t!("dock-installing", agent = kind.label()),
        };
        self.notify(AlertKind::Info, &title, &what, None, cx);
        cx.spawn_in(window, async move |this, cx| {
            let installed = cx
                .background_spawn(crate::guard::task(async move {
                    crate::agent::install_adapter(kind)
                }))
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                match installed.map(|()| crate::agent::login_command(kind)) {
                    Ok(Some(cmd)) => this.spawn_terminal_command(Some(cmd), true, window, cx),
                    Ok(None) => this.notify(
                        AlertKind::Failure,
                        &title,
                        &kind.missing(),
                        Some(super::island::Open::Install(kind)),
                        cx,
                    ),
                    Err(e) => this.notify(
                        AlertKind::Failure,
                        &title,
                        &t!(
                            "dock-install-failed",
                            agent = kind.label(),
                            error = format!("{e:#}")
                        ),
                        None,
                        cx,
                    ),
                }
            });
        })
        .detach();
    }

    /// The connections, made the first time they are asked for.
    pub(super) fn connections(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Entity<crate::connections_view::Connections> {
        self.connections
            .get_or_insert_with(|| {
                cx.new(
                    |_| crate::connections_view::Connections::new(crate::connections::registry()),
                )
            })
            .clone()
    }

    /// Runs a connection's sign-in, sign-out or install in a terminal. An
    /// agent's goes through `sign_in` and `sign_out`, which install its
    /// adapter first when they need to.
    pub(super) fn connection_command(
        &mut self,
        id: &str,
        action: crate::settings_view::AccountAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::connection::{Install, SignIn, SignOut, Status};
        use crate::settings_view::AccountAction;
        if let Some(kind) = crate::connection::agents::kind(id) {
            match action {
                AccountAction::SignIn => return self.sign_in(kind, window, cx),
                AccountAction::SignOut => return self.sign_out(kind, window, cx),
                AccountAction::Install => {}
            }
        }
        let connections = self.connections(cx);
        let connections = connections.read(cx);
        let Some(c) = connections.registry().get(id) else {
            return;
        };
        let command = match action {
            AccountAction::SignIn => match c.sign_in() {
                Some(SignIn::Terminal { program, args }) => Some((program, args)),
                Some(SignIn::Account) => return self.open_account_sign_in(window, cx),
                _ => None,
            },
            AccountAction::SignOut => match c.sign_out() {
                Some(SignOut::Terminal { program, args }) => Some((program, args)),
                _ => None,
            },
            AccountAction::Install => match connections.status(id) {
                Some(Status::Missing {
                    install: Install::Command { program, args },
                }) => Some((program.clone(), args.clone())),
                _ => None,
            },
        };
        if let Some((program, args)) = command {
            let cmd = std::iter::once(program).chain(args).collect();
            self.spawn_terminal_command(Some(cmd), true, window, cx);
        }
    }

    /// Opens `kind`'s sign-out in a terminal, or says why it can't.
    pub(super) fn sign_out(
        &mut self,
        kind: crate::agent::AgentKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let title = t!("dock-sign-out", agent = kind.label());
        let cmd = crate::agent::logout_command(kind);
        self.run_account_command(&title, kind, cmd, window, cx);
    }

    /// Runs one of `kind`'s account commands in a terminal. `cmd` is `None`
    /// when the agent's CLI wasn't found. `what` names the command in the
    /// notice shown when it can't run.
    pub(super) fn run_account_command(
        &mut self,
        title: &str,
        kind: crate::agent::AgentKind,
        cmd: Option<Vec<String>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match cmd {
            Some(cmd) => self.spawn_terminal_command(Some(cmd), true, window, cx),
            // "View" on the notice opens the page that says how to install it.
            None => self.notify(
                crate::island::AlertKind::Failure,
                title,
                &kind.missing(),
                Some(super::island::Open::Install(kind)),
                cx,
            ),
        }
    }

    /// Runs `command` in a terminal of the home folder, shown in the
    /// welcome's place, replacing one already there. When it exits, the
    /// welcome comes back; when a project is added first, it moves to that
    /// project's dock (`adopt_terminal_alone`).
    fn spawn_terminal_alone(
        &mut self,
        command: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let home = crate::platform::home();
        let terminal = match Terminal::spawn(home.clone(), Some(command), cx) {
            Ok(t) => t,
            Err(e) => {
                eprintln!(
                    "arakun: could not start a shell in {}: {e:#}",
                    home.display()
                );
                return;
            }
        };
        let view = cx.new(|cx| TerminalView::new(terminal.clone(), window, cx));
        let events = cx.subscribe_in(
            &terminal,
            window,
            |this, terminal, ev: &TerminalEvent, _, cx| {
                let ours = this
                    .terminal_alone
                    .as_ref()
                    .is_some_and(|a| a.terminal == *terminal);
                match ev {
                    TerminalEvent::Exited if ours => {
                        this.terminal_alone = None;
                        cx.notify();
                    }
                    TerminalEvent::TitleChanged => cx.notify(),
                    _ => {}
                }
            },
        );
        window.focus(&view.focus_handle(cx), cx);
        self.terminal_alone = Some(TerminalAlone {
            terminal,
            view,
            _events: events,
        });
        cx.notify();
    }

    /// A project was added while a terminal showed in the welcome's place:
    /// it goes on in that project's dock, so a sign-in isn't cut short.
    pub(super) fn adopt_terminal_alone(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.has_projects() {
            return;
        }
        let Some(alone) = self.terminal_alone.take() else {
            return;
        };
        let path = self.env().path.clone();
        if !crate::model::Remote::is_path(&path) {
            self.add_terminal(&path, alone.terminal, true, window, cx);
        }
    }

    /// Runs `command` in a new terminal of `env_path`; it prints `[exit N]`
    /// when done and keeps the output on screen until Enter opens a shell,
    /// even when the command calls `exit` or is stopped with Ctrl+C. The
    /// command runs at lower priority; the shell left afterwards doesn't.
    /// Finished runs nobody opened are pruned first. Returns the terminal's index.
    pub(super) fn run_in_terminal(
        &mut self,
        env_path: &std::path::Path,
        command: &str,
        focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<usize> {
        self.run_in_terminal_with_env(env_path, command, Vec::new(), focus, window, cx)
    }

    /// [`Self::run_in_terminal`] with `env` set, as for a session that is
    /// held to what its bot may do. A server's terminal takes none.
    pub(super) fn run_in_terminal_with_env(
        &mut self,
        env_path: &std::path::Path,
        command: &str,
        env: Vec<(String, String)>,
        focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<usize> {
        self.prune_finished_runs(env_path, command, cx);
        let i = if crate::model::Remote::is_path(env_path) {
            // The server wraps it for its own shell.
            self.spawn_server_terminal(env_path, Some(command.to_string()), focus, window, cx)?
        } else {
            let cmd = crate::platform::run_then_shell(command);
            self.spawn_terminal_with_env(env_path, Some(cmd), env, focus, window, cx)?
        };
        self.runs_command(env_path, i, command)
    }

    /// [`Self::run_in_terminal`] on this computer, with `env` added to the
    /// command's environment, which writes its exit code to `code_file`
    /// (`automation::ExitFile`).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn run_and_tell(
        &mut self,
        env_path: &std::path::Path,
        command: &str,
        env: Vec<(String, String)>,
        code_file: &std::path::Path,
        focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<usize> {
        self.prune_finished_runs(env_path, command, cx);
        let cmd = crate::platform::run_then_shell_telling(command, code_file);
        let i = self.spawn_terminal_with_env(env_path, Some(cmd), env, focus, window, cx)?;
        self.runs_command(env_path, i, command)
    }

    /// [`Self::run_in_terminal`] on a server, with `env` added to the command's
    /// environment. `Terminal::command_code` has its exit code.
    pub(super) fn run_on_server_and_tell(
        &mut self,
        env_path: &std::path::Path,
        command: &str,
        env: Vec<(String, String)>,
        focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<usize> {
        self.prune_finished_runs(env_path, command, cx);
        let run = Some(command.to_string());
        let i = self.open_server_terminal(env_path, run, Some(env), focus, window, cx)?;
        self.runs_command(env_path, i, command)
    }

    fn runs_command(&mut self, env: &std::path::Path, i: usize, command: &str) -> Option<usize> {
        let tab = self.find_env_mut(env)?.terminals.get_mut(i)?;
        tab.command = Some(command.into());
        Some(i)
    }

    /// Closes the terminals of finished runs still waiting for Enter: those of
    /// `command` (the new run replaces them) and all but the newest
    /// `KEEP_FINISHED_RUNS` others, so repeated runs don't pile up. One whose
    /// shell was opened stays, and so does one on screen unless the new run
    /// replaces it. Focus doesn't move.
    fn prune_finished_runs(
        &mut self,
        env_path: &std::path::Path,
        command: &str,
        cx: &mut Context<Self>,
    ) {
        const KEEP_FINISHED_RUNS: usize = 4;
        let Some(env) = self.find_env(env_path) else {
            return;
        };
        let finished: Vec<(gpui::EntityId, bool)> = env
            .terminals
            .iter()
            .filter(|t| {
                t.command.is_some()
                    && super::commands::run_waiting(&t.terminal.read(cx).recent_text(4))
            })
            .map(|t| {
                (
                    t.terminal.entity_id(),
                    t.command.as_deref() == Some(command),
                )
            })
            .filter(|&(id, same)| same || !self.terminal_on_screen(env_path, id))
            .collect();
        let others = finished.iter().filter(|(_, same)| !same).count();
        let mut extra = others.saturating_sub(KEEP_FINISHED_RUNS);
        let close: Vec<gpui::EntityId> = finished
            .into_iter()
            .filter_map(|(id, same)| {
                if !same && extra == 0 {
                    return None;
                }
                extra -= usize::from(!same);
                Some(id)
            })
            .collect();
        if close.is_empty() {
            return;
        }
        let env = self.find_env_mut(env_path).expect("env looked up above");
        let active = env
            .terminals
            .get(env.active_terminal)
            .map(|t| t.terminal.entity_id());
        env.terminals.retain(|t| {
            let keep = !close.contains(&t.terminal.entity_id());
            if !keep {
                t.terminal.read(cx).kill();
            }
            keep
        });
        env.active_terminal = active
            .and_then(|a| {
                env.terminals
                    .iter()
                    .position(|t| t.terminal.entity_id() == a)
            })
            .unwrap_or(env.terminals.len().saturating_sub(1));
        cx.notify();
    }

    /// A terminal in any environment; the dock only opens for the visible one.
    pub(super) fn spawn_terminal_in(
        &mut self,
        env_path: &std::path::Path,
        command: Option<Vec<String>>,
        focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<usize> {
        self.spawn_terminal_with_env(env_path, command, Vec::new(), focus, window, cx)
    }

    /// [`Self::spawn_terminal_in`] with `env` set for `command` only, such as
    /// a registry agent's private home for its sign-in.
    pub(super) fn spawn_terminal_with_env(
        &mut self,
        env_path: &std::path::Path,
        command: Option<Vec<String>>,
        env: Vec<(String, String)>,
        focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<usize> {
        if crate::model::Remote::is_path(env_path)
            || self.find_env(env_path).is_some_and(|e| e.making)
        {
            return None;
        }
        let terminal = match Terminal::spawn_with_env(env_path.to_path_buf(), command, env, cx) {
            Ok(t) => t,
            Err(e) => {
                eprintln!(
                    "arakun: could not start a shell in {}: {e:#}",
                    env_path.display()
                );
                return None;
            }
        };
        self.add_terminal(env_path, terminal, focus, window, cx)
    }

    /// Puts `terminal` in the dock of `env_path`, as its newest tab, and
    /// returns its index there.
    pub(super) fn add_terminal(
        &mut self,
        env_path: &std::path::Path,
        terminal: Entity<Terminal>,
        focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<usize> {
        let visible = self.has_projects() && self.env().path == env_path;
        let cwd = env_path.to_path_buf();
        let view = cx.new(|cx| TerminalView::new(terminal.clone(), window, cx));
        let events = cx.subscribe_in(
            &terminal,
            window,
            move |this, terminal, ev: &TerminalEvent, window, cx| match ev {
                // One that ended before anything was typed in it could not
                // start, or ran by itself: it stays to show what it printed.
                TerminalEvent::Exited if !terminal.read(cx).typed() => {
                    this.reload_file_tabs(&cwd, cx);
                    cx.notify();
                }
                TerminalEvent::Exited => {
                    let id = terminal.entity_id();
                    this.close_terminal(&cwd, id, window, cx);
                    this.reload_file_tabs(&cwd, cx);
                }
                TerminalEvent::Activity => {
                    let id = terminal.entity_id();
                    let on_screen = this.terminal_on_screen(&cwd, id);
                    if let Some(env) = this.find_env_mut(&cwd)
                        && let Some(tab) = env
                            .terminals
                            .iter_mut()
                            .find(|t| t.terminal.entity_id() == id)
                        && !on_screen
                        && !tab.unseen
                    {
                        tab.unseen = true;
                        cx.notify();
                    }
                }
                TerminalEvent::TitleChanged | TerminalEvent::Bell => cx.notify(),
                TerminalEvent::ProgramStatus => {
                    let record = terminal.read(cx).program_status().cloned();
                    this.program_changed(&cwd, terminal.entity_id(), record, window, cx);
                }
                TerminalEvent::Notice { title, body } => {
                    let id = terminal.entity_id();
                    this.program_notice(&cwd, id, title.clone(), body, window, cx);
                }
            },
        );
        let env = self.find_env_mut(env_path)?;
        env.terminals_opened += 1;
        env.terminals.push(TermTab {
            terminal,
            view,
            number: env.terminals_opened,
            command: None,
            unseen: !visible,
            program: None,
            notices: model::NoticeGate::default(),
            _events: events,
        });
        env.active_terminal = env.terminals.len() - 1;
        let index = env.active_terminal;
        if visible {
            self.dock_open = true;
            if focus {
                self.focus_terminal(window, cx);
            }
        }
        cx.notify();
        Some(index)
    }

    /// A dock terminal's program said how it is doing. Its tab, the
    /// environment's mark and the island follow it, and one that starts to
    /// wait on the person out of their sight says so.
    fn program_changed(
        &mut self,
        env_path: &std::path::Path,
        id: gpui::EntityId,
        record: Option<crate::terminal::osc::Record>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::terminal::osc::State;
        let seen = self.terminal_on_screen(env_path, id) && window.is_window_active();
        let Some(tab) = self.find_env_mut(env_path).and_then(|e| {
            e.terminals
                .iter_mut()
                .find(|t| t.terminal.entity_id() == id)
        }) else {
            return;
        };
        let was = tab.program.as_ref().map(|(r, since)| (r.state(), *since));
        let state = record.as_ref().map(|r| r.state());
        let since = match was {
            Some((before, since)) if Some(before) == state => since,
            _ => model::unix_now(),
        };
        let asks = state == Some(State::Blocked) && was.map(|(s, _)| s) != state;
        let body = record.as_ref().and_then(|r| r.msg.clone());
        tab.program = record.map(|r| (r, since));
        let (number, title) = (tab.number, tab.terminal.read(cx).title());
        if asks && !seen {
            let body = body.unwrap_or_else(|| t!("dock-program-waits").to_string());
            let open = Open::Terminal {
                env: env_path.to_path_buf(),
                number,
            };
            self.notify(AlertKind::Input, &title, &body, Some(open), cx);
        }
        self.feed_island(window, cx);
        cx.notify();
    }

    /// A dock terminal's program asked for a notification (OSC 9 or OSC
    /// 777). None while the person looks at that terminal.
    fn program_notice(
        &mut self,
        env_path: &std::path::Path,
        id: gpui::EntityId,
        title: Option<String>,
        body: &str,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.terminal_on_screen(env_path, id) && window.is_window_active() {
            return;
        }
        let Some(tab) = self.find_env_mut(env_path).and_then(|e| {
            e.terminals
                .iter_mut()
                .find(|t| t.terminal.entity_id() == id)
        }) else {
            return;
        };
        let terminal = tab.terminal.read(cx).title().to_string();
        // The program writes its title: the terminal's own says where it is from.
        let title = match title {
            Some(title) => t!(
                "dock-program-notice-title",
                terminal = terminal,
                title = title
            )
            .to_string(),
            None => terminal,
        };
        let open = Open::Terminal {
            env: env_path.to_path_buf(),
            number: tab.number,
        };
        match tab
            .notices
            .offer(&format!("{title}\n{body}"), std::time::Instant::now())
        {
            model::Gate::Show => self.notify(AlertKind::Info, &title, body, Some(open), cx),
            model::Gate::Hold { first: true } => {
                let env = env_path.to_path_buf();
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(model::NOTICE_EVERY).await;
                    let _ = this.update(cx, |this, cx| this.release_notices(&env, id, cx));
                })
                .detach();
            }
            model::Gate::Hold { first: false } | model::Gate::Drop => {}
        }
    }

    /// One notice for those a terminal's program sent while [`program_notice`]
    /// held them back.
    fn release_notices(
        &mut self,
        env_path: &std::path::Path,
        id: gpui::EntityId,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.find_env_mut(env_path).and_then(|e| {
            e.terminals
                .iter_mut()
                .find(|t| t.terminal.entity_id() == id)
        }) else {
            return;
        };
        let held = tab.notices.release(std::time::Instant::now());
        if held == 0 {
            return;
        }
        let title = tab.terminal.read(cx).title().to_string();
        let open = Open::Terminal {
            env: env_path.to_path_buf(),
            number: tab.number,
        };
        let body = t!("dock-program-more-notices", count = held).to_string();
        self.notify(AlertKind::Info, &title, &body, Some(open), cx);
    }

    /// The dock terminal numbered `number` in the environment at `env_path`,
    /// on screen and focused.
    pub(super) fn show_terminal(
        &mut self,
        env_path: &std::path::Path,
        number: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((pi, ei)) = self.env_position(env_path) else {
            return;
        };
        if (pi, ei) != (self.active_project, self.projects[pi].active_env) {
            self.select_env(pi, ei, window, cx);
        }
        let Some(i) = self.env().terminals.iter().position(|t| t.number == number) else {
            return;
        };
        self.dock_open = true;
        self.select_terminal(i, window, cx);
    }

    pub(super) fn terminal_on_screen(
        &self,
        env_path: &std::path::Path,
        id: gpui::EntityId,
    ) -> bool {
        self.dock_open
            && self.has_projects()
            && self.env().path == env_path
            && self
                .env()
                .terminals
                .get(self.env().active_terminal)
                .is_some_and(|t| t.terminal.entity_id() == id)
    }

    pub(super) fn focus_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let env = self.env_mut();
        let i = env.active_terminal;
        if let Some(tab) = env.terminals.get_mut(i) {
            tab.unseen = false;
            let handle = tab.view.focus_handle(cx);
            window.focus(&handle, cx);
        }
    }

    pub(super) fn select_terminal(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.env_mut().active_terminal = index;
        self.focus_terminal(window, cx);
        cx.notify();
    }

    pub(super) fn close_terminal(
        &mut self,
        env_path: &std::path::Path,
        id: gpui::EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let visible = self.has_projects() && self.env().path == env_path;
        let Some(env) = self.find_env_mut(env_path) else {
            return;
        };
        let Some(i) = env
            .terminals
            .iter()
            .position(|t| t.terminal.entity_id() == id)
        else {
            return;
        };
        let tab = env.terminals.remove(i);
        tab.terminal.read(cx).kill();
        if env.active_terminal > i || env.active_terminal >= env.terminals.len() {
            env.active_terminal = env.active_terminal.saturating_sub(1);
        }
        let empty = env.terminals.is_empty();
        if visible {
            if empty {
                self.dock_open = false;
                self.save(cx);
                self.focus_composer(window, cx);
            } else {
                self.focus_terminal(window, cx);
            }
        }
        // Its program's row leaves the island now, not at the next feed.
        self.feed_island(window, cx);
        cx.notify();
    }

    pub(super) fn render_dock(
        &self,
        viewport_h: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        // A hidden element registers no click listeners, so a close button
        // that only shows on hover could not be pressed by a screen reader.
        let hide_close = !window.is_a11y_active();
        let env = self.env();
        let dock_open = self.dock_open;
        let env_path = env.path.clone();
        let (added, removed) = env.diff_totals();
        let path = env.path.clone();
        let mut tabs = div()
            .id("term-tabs")
            .role(gpui::Role::TabList)
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .h_full()
            .gap(crate::ui::sp(2.))
            .overflow_x_scroll();
        for (i, tab) in env.terminals.iter().enumerate() {
            let active = i == env.active_terminal;
            let group: SharedString = format!("term-{i}").into();
            let terminal = tab.terminal.read(cx);
            let title = terminal.title();
            let exited = terminal.has_exited().is_some();
            let status = tab.program_status();
            let label: SharedString = match status.and_then(super::rail::status_words) {
                Some(words) => t!(
                    "dock-terminal-status",
                    title = title.to_string(),
                    status = words.to_string()
                ),
                None => title.clone(),
            };
            let asks = tab.program.as_ref().and_then(|(r, _)| r.msg.clone());
            let id = tab.terminal.entity_id();
            let close_path = env_path.clone();
            tabs = tabs.child(
                ui::tab(("term", i), label, active)
                    .w(px(DOCK_TAB_W))
                    .min_w(px(ui::TAB_MIN_W))
                    .h(px(ui::DOCK_TAB_H))
                    .group(group.clone())
                    .pr(crate::ui::sp(4.) + px(ui::TAB_CLOSE_ROOM))
                    .child(icon("computer-terminal01", 14.).text_color(if active {
                        theme::content()
                    } else {
                        theme::text_subtle()
                    }))
                    .child(
                        div()
                            .flex_none()
                            .ty(Type::Caption)
                            .text_color(theme::text_faint())
                            .child(tab.number.to_string()),
                    )
                    .child(div().flex_1().min_w_0().truncate().child(title.clone()))
                    .when_some(asks, |d, msg| d.tooltip(ui::tip_text(msg)))
                    .when_some(status, |d, status| d.child(super::rail::status_dot(status)))
                    .when(tab.unseen && !active && status.is_none(), |d| {
                        d.child(
                            div()
                                .flex_none()
                                .size(px(6.))
                                .rounded_full()
                                .bg(theme::text()),
                        )
                    })
                    .when(exited, |d| d.opacity(0.6))
                    .child(
                        div()
                            .id(("term-close", i))
                            .map(|d| {
                                ui::labelled(
                                    d,
                                    gpui::Role::Button,
                                    t!("dock-close-terminal", title = title.to_string()),
                                )
                            })
                            .absolute()
                            .right(px(4.))
                            .top(px(DOCK_TAB_CLOSE_TOP))
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(20.))
                            .rounded(crate::ui::rad(4.))
                            .when(!active && hide_close, |d| {
                                d.invisible().group_hover(group.clone(), |s| s.visible())
                            })
                            .hover(|s| s.bg(theme::fill_selected()))
                            .child(icon("cancel01", 12.).text_color(theme::text_subtle()))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.close_terminal(&close_path, id, window, cx);
                            })),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.select_terminal(i, window, cx);
                    })),
            );
        }

        // Built before the header, whose closures hold on to `cx`.
        let mut running = self.running_chip(cx);
        // The dock's header doubles as the status strip: branch, path and CI
        // chips on the left; terminal controls on the right.
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(ui::DOCK_BAR_H))
            // Chips and icon buttons are as tall as the dock's tabs, so one
            // inset for this 32 px header matches the sides to the top.
            .pl(ui::dock_inset())
            .pr(ui::dock_inset())
            .gap(crate::ui::sp(6.))
            .ty(Type::Caption)
            .text_color(theme::text_subtle())
            // A folder outside a repository has no branch and nothing to show changed.
            .when(!env.branch.is_empty(), |d| {
                d.child(
                    div()
                        .id("status-branch")
                        .flex()
                        .items_center()
                        .gap(crate::ui::sp(6.))
                        .h(px(ui::DOCK_TAB_H))
                        .px(crate::ui::sp(6.))
                        .rounded(ui::nested(ui::RADIUS_XL, ui::DOCK_INSET))
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::fill_selected()).text_color(theme::content()))
                        .child(icon("git-branch", 12.).text_color(theme::text_subtle()))
                        .child(env.branch.clone())
                        .when(added + removed > 0, |d| {
                            d.child(
                                div()
                                    .text_color(theme::diff_add())
                                    .child(format!("+{added}")),
                            )
                            .child(
                                div()
                                    .text_color(theme::diff_del())
                                    .child(format!("-{removed}")),
                            )
                        })
                        .on_click(cx.listener(|this, _, _, cx| this.show_changes(cx))),
                )
            })
            .when(
                env.sync.ahead + env.sync.behind > 0 || env.pr.is_some(),
                |d| {
                    let (ahead, behind) = (env.sync.ahead, env.sync.behind);
                    let pr = env.pr.clone();
                    let branch = env.branch.to_string();
                    d.child(
                        div()
                            .id("status-sync")
                            .flex()
                            .items_center()
                            .gap(crate::ui::sp(6.))
                            .h(px(ui::DOCK_TAB_H))
                            .px(crate::ui::sp(6.))
                            .rounded(ui::nested(ui::RADIUS_XL, ui::DOCK_INSET))
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::fill_selected()).text_color(theme::content()))
                            .tooltip(ui::tip_text(t!("dock-show-in-branches")))
                            .when(ahead > 0, |d| d.child(format!("↑{ahead}")))
                            .when(behind > 0, |d| d.child(format!("↓{behind}")))
                            .when_some(pr, |d, pr| {
                                let color: Hsla = match pr.state.as_str() {
                                    "MERGED" => theme::pr_merged().into(),
                                    "OPEN" if pr.is_draft => theme::mix(0.55),
                                    "OPEN" => theme::pr_open().into(),
                                    _ => theme::mix(0.45),
                                };
                                d.child(icon("git-pull-request", 12.).text_color(color))
                                    .child(div().text_color(color).child(format!("#{}", pr.number)))
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.reveal_branch(branch.clone(), window, cx)
                            })),
                    )
                },
            )
            .child(
                div()
                    .id("status-path")
                    .flex()
                    .items_center()
                    .gap(crate::ui::sp(6.))
                    .h(px(ui::DOCK_TAB_H))
                    .px(crate::ui::sp(6.))
                    .rounded(ui::nested(ui::RADIUS_XL, ui::DOCK_INSET))
                    .cursor_pointer()
                    .font_family(theme::FONT_MONO)
                    .text_color(theme::text_faint())
                    .hover(|s| s.bg(theme::fill_selected()).text_color(theme::content()))
                    .map(|d| {
                        let full = path.display().to_string();
                        if crate::agent::was_copied(&full) {
                            d.child(icon("tick02", 12.).text_color(theme::content()))
                                .child(t!("dock-copied-path"))
                        } else {
                            d.child(pretty_path(&path))
                        }
                    })
                    .on_click(move |_, window, cx| {
                        crate::agent::copy_with_feedback(&path.display().to_string(), window, cx)
                    }),
            )
            .map(|d| {
                let (branch_ci, deploy) = self.status_ci(cx);
                d.when_some(branch_ci, |d, (state, run)| {
                    let id = run.id;
                    let color: Hsla = match state {
                        ci::State::Failed => theme::failed().into(),
                        ci::State::Running | ci::State::Queued => theme::attention().into(),
                        _ => theme::mix(0.55),
                    };
                    d.child(
                        div()
                            .id("status-ci")
                            .flex()
                            .items_center()
                            .gap(crate::ui::sp(6.))
                            .h(px(ui::DOCK_TAB_H))
                            .px(crate::ui::sp(6.))
                            .rounded(ui::nested(ui::RADIUS_XL, ui::DOCK_INSET))
                            .cursor_pointer()
                            .text_color(color)
                            .when(state == ci::State::Failed, |d| d.bg(color.opacity(0.12)))
                            .hover(|s| s.bg(theme::fill_selected()))
                            .child(ci_mark(state))
                            .child(runs::ci_chip_label(state, &run))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_runs_tab(Some(id), window, cx)
                            })),
                    )
                })
                .when_some(deploy, |d, run| {
                    let (id, state) = (run.id, run.state());
                    d.child(
                        div()
                            .id("status-deploy")
                            .flex()
                            .items_center()
                            .gap(crate::ui::sp(6.))
                            .h(px(ui::DOCK_TAB_H))
                            .px(crate::ui::sp(6.))
                            .rounded(ui::nested(ui::RADIUS_XL, ui::DOCK_INSET))
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::fill_selected()).text_color(theme::content()))
                            .child(icon("cloud-upload", 12.).text_color(theme::text_subtle()))
                            .child(t!("dock-production", branch = run.head_branch.to_string()))
                            .child(ci_mark(state))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_runs_tab(Some(id), window, cx)
                            })),
                    )
                })
            })
            .when(crate::ui_zoom::pct() != 100, |d| {
                d.child(
                    div()
                        .id("status-zoom")
                        .flex()
                        .items_center()
                        .gap(crate::ui::sp(6.))
                        .h(px(ui::DOCK_TAB_H))
                        .px(crate::ui::sp(6.))
                        .rounded(ui::nested(ui::RADIUS_XL, ui::DOCK_INSET))
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::fill_selected()).text_color(theme::content()))
                        .tooltip(ui::tip_text(crate::platform::shortcut_label(&t!(
                            "dock-reset-zoom"
                        ))))
                        .child(icon("search01", 12.).text_color(theme::text_subtle()))
                        .child(format!("{}%", crate::ui_zoom::pct()))
                        .on_click(cx.listener(|this, _, window, cx| this.zoom_to(100, window, cx))),
                )
            })
            .when(dock_open, |d| {
                d.child(tabs).children(running.take()).child(
                    div()
                        .flex()
                        .gap(crate::ui::sp(2.))
                        .child(
                            icon_button("term-add", "add01", 14., t!("dock-new-terminal"))
                                .on_click(
                                    cx.listener(|this, _, window, cx| {
                                        this.new_terminal(window, cx)
                                    }),
                                ),
                        )
                        .child(
                            icon_button("term-hide", "arrow-down01", 14., t!("dock-hide-terminal"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.set_dock(false, window, cx)
                                })),
                        ),
                )
            })
            .when(!dock_open, |d| {
                d.child(div().flex_1()).children(running.take()).child(
                    div()
                        .id("status-terminal")
                        .flex()
                        .items_center()
                        .gap(crate::ui::sp(6.))
                        .h(px(ui::DOCK_TAB_H))
                        .px(crate::ui::sp(6.))
                        .rounded(ui::nested(ui::RADIUS_XL, ui::DOCK_INSET))
                        .cursor_pointer()
                        .text_color(theme::text_faint())
                        .hover(|s| s.bg(theme::fill_selected()).text_color(theme::content()))
                        .child(icon("computer-terminal01", 14.).text_color(theme::text_faint()))
                        .child(t!("dock-terminal"))
                        .on_click(
                            cx.listener(|this, _, window, cx| this.set_dock(true, window, cx)),
                        ),
                )
            });

        let body: AnyElement = match env.terminals.get(env.active_terminal) {
            Some(tab) => div()
                .flex_1()
                .min_h_0()
                .pl(crate::ui::sp(10.))
                .pt(crate::ui::sp(6.))
                // Cached: the terminal follows its own output, and a frame
                // that only moves a loop elsewhere doesn't lay out its grid.
                .child(
                    gpui::AnyView::from(tab.view.clone())
                        .cached(gpui::StyleRefinement::default().size_full()),
                )
                .into_any_element(),
            None => panel_empty(&t!("dock-no-terminals")).into_any_element(),
        };

        let handle = div()
            .id("dock-resize")
            .absolute()
            .top(px(-3.))
            .left_0()
            .right_0()
            .h(px(6.))
            .cursor_row_resize()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.dock_drag = true;
                    cx.stop_propagation();
                    cx.notify();
                }),
            );

        // Open, the terminal is a sheet like the center. Closed, only its
        // header is left, as the status line on the window itself.
        let card = if dock_open {
            ui::card().bg(theme::sheet())
        } else {
            div()
        };
        card.id("dock-card")
            .map(ui::stop_window_move)
            .relative()
            .flex()
            .flex_col()
            .flex_none()
            // Open, the user's height, or less when the window got shorter
            // since; closed, as tall as its header, from the layout itself: a
            // fixed number here pushed the chips to the bottom.
            .when(dock_open, |d| {
                d.h(px(self.dock_height.min(dock_max_h(viewport_h))))
            })
            // Always there, so the content doesn't move by a pixel when a
            // drag starts; seen only while dragging.
            .border_1()
            .border_color(if self.dock_drag {
                theme::border_strong()
            } else {
                gpui::transparent_black()
            })
            .child(header)
            .when(dock_open, |d| d.child(body).child(handle))
    }
}

/// A terminal shown in the welcome's place, for a sign-in with no project.
pub(super) struct TerminalAlone {
    pub(super) terminal: Entity<Terminal>,
    view: Entity<TerminalView>,
    _events: Subscription,
}

impl TerminalAlone {
    pub(super) fn view(&self) -> &Entity<TerminalView> {
        &self.view
    }
}
