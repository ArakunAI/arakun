//! What `arakun <command>` does in the window (see `crate::control`).

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use futures::StreamExt as _;
use futures::channel::oneshot;
use gpui::{App, Context, Window};

use super::Shell;
use crate::actions::{self, Act, ArgKind, Caller, Refusal};
use crate::control::{self, ActionRequest, Reply, Request};
use crate::island::AlertKind;
use crate::model::{Status, TabKind};
use crate::t;

impl Shell {
    /// Answers commands from the control socket for as long as the window lives.
    pub(super) fn listen_for_commands(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mut incoming) = control::serve() else {
            return;
        };
        self._control = Some(cx.spawn_in(window, async move |this, cx| {
            while let Some((req, done)) = incoming.next().await {
                // Page commands wait on the page, so they answer later, on their own.
                if req.cmd == "dev" {
                    let reply = match crate::dev::handle(&req) {
                        Ok(steps) => cx
                            .update(|window, cx| crate::dev::play(steps, window, cx))
                            .map_or_else(
                                // l10n: CLI reply to `arakun <command>`, printed in a terminal.
                                |_| Reply::err("the window is gone"),
                                |r| r.map_or_else(Reply::err, |()| Reply::ok("")),
                            ),
                        Err(reply) => reply,
                    };
                    let _ = done.send(reply);
                    continue;
                }
                if req.cmd == "rename" {
                    let _ = this.update(cx, |this, cx| this.rename_command(req, done, cx));
                    continue;
                }
                // The card answers once the user did, so it waits on its own.
                if req.cmd == "secret" {
                    secret_command(&req, done, cx);
                    continue;
                }
                if req.cmd == "peer-review" {
                    let _ = this.update(cx, |shell, cx| {
                        // No fallback to the visible project for a caller elsewhere.
                        let env = crate::platform::canonicalize(&req.cwd)
                            .ok()
                            .and_then(|p| shell.env_for(&p));
                        shell.teams_view.update(cx, |v, cx| {
                            v.peer_request(env.as_deref(), &req.args, done, cx);
                        });
                    });
                    continue;
                }
                if req.cmd == "action" {
                    let _ = this.update_in(cx, |this, window, cx| {
                        this.action_command(req, done, window, cx)
                    });
                    continue;
                }
                if req.cmd == "page" {
                    let _ = this.update_in(cx, |this, window, cx| {
                        this.page_command(req, done, window, cx)
                    });
                    continue;
                }
                if req.cmd == "run"
                    && let Some(wait) = ReadyWait::parse(&req.args)
                {
                    let _ = this.update_in(cx, |this, window, cx| {
                        this.run_and_wait(req, wait, done, window, cx)
                    });
                    continue;
                }
                let reply = this
                    .update_in(cx, |this, window, cx| this.run_command(req, window, cx))
                    // l10n: CLI reply to `arakun <command>`, printed in a terminal.
                    .unwrap_or_else(|_| Reply::err("the window is gone"));
                let _ = done.send(reply);
            }
        }));
        if let Some(dir) = control::open_at_start() {
            self.add_or_show(&dir, window, cx);
        }
    }

    /// Quits a moment later, once the answer to the command is on its way.
    pub(super) fn quit_soon(cx: &mut Context<Self>) {
        cx.spawn(async move |_, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(300))
                .await;
            cx.update(|cx| cx.quit());
        })
        .detach();
    }

    fn run_command(&mut self, req: Request, window: &mut Window, cx: &mut Context<Self>) -> Reply {
        let arg = req.args.first().cloned().unwrap_or_default();
        // A handle is not the value it stands for; typed, it would fail or leak.
        if req.cmd == "run"
            && let Err(e) = crate::agent::secret::refuse_handle(&arg)
        {
            return Reply::err(e);
        }
        if req.cmd == "add" {
            return self.add_or_show(Path::new(&arg), window, cx);
        }
        if req.cmd == "show" {
            crate::background::show(window);
            return Reply::ok("");
        }
        if req.cmd == "quit" {
            Self::quit_soon(cx);
            return Reply::ok("");
        }
        if req.cmd == "ls" {
            return Reply::ok(self.listing());
        }
        if req.cmd == "artifact" {
            return self.artifact_url(&req);
        }
        // `arakun` run again while this one holds the state: it exits and
        // this window comes up instead.
        if req.cmd == "focus" {
            window.activate_window();
            // l10n: CLI reply to `arakun <command>`, printed in a terminal.
            return Reply::ok("arakun is already running; brought its window up");
        }
        if req.cmd == "palette" {
            crate::background::show(window);
            if !matches!(self.modal, Some((super::Modal::Palette(_), _))) {
                self.open_palette(window, cx);
            }
            // l10n: CLI reply to `arakun <command>`, printed in a terminal.
            return Reply::ok("palette open");
        }
        if req.cmd == "agent" {
            return self.agent_command(&req, window, cx);
        }
        #[cfg(feature = "team")]
        if req.cmd == "team" {
            return self.team_command(&req.args, window, cx);
        }
        if req.cmd == "restart" {
            if !cfg!(unix) {
                // l10n: CLI reply to `arakun <command>`, printed in a terminal.
                return Reply::err("arakun restart works on Linux only for now");
            }
            return self.restart_command(&req.args, cx);
        }
        let Some(env_path) = self.command_env(&req) else {
            // l10n: CLI reply to `arakun <command>`, printed in a terminal.
            return Reply::err("no project is open in arakun");
        };
        let visible = self.has_projects() && self.env().path == env_path;
        let place = self.env_label(&env_path);
        let where_ = if visible {
            String::new()
        } else {
            // l10n: CLI reply to `arakun <command>`, printed in a terminal.
            format!(" in {place} (not on screen)")
        };
        match req.cmd.as_str() {
            #[cfg(feature = "canvas")]
            "canvas" if arg == "--stats" => {
                Reply::ok(self.canvas_view.update(cx, |v, _| v.take_stats()))
            }
            #[cfg(feature = "canvas")]
            "canvas" if arg == "--bench" => {
                let num = |i: usize, d: f32| {
                    req.args
                        .get(i)
                        .and_then(|a| a.parse::<f32>().ok())
                        .unwrap_or(d)
                };
                match self
                    .canvas_view
                    .update(cx, |v, cx| v.start_bench(num(1, 0.3), num(2, 2400.), cx))
                {
                    Ok(m) => Reply::ok(m),
                    Err(e) => Reply::err(e),
                }
            }
            #[cfg(feature = "canvas")]
            "canvas" => {
                self.open_canvas_tab(Some(arg.clone()), window, cx);
                // l10n: CLI reply to `arakun <command>`, printed in a terminal.
                Reply::ok(format!("opening {arg} in the Canvas tab{where_}"))
            }
            "browse" => {
                // `-b`: the tab joins the strip behind the one in front.
                let background = req.args.get(1).is_some_and(|a| a == "background");
                let activate = !req.side && !background;
                let id = self.push_browser_tab(&env_path, arg.clone(), activate, false, window, cx);
                if req.side
                    && let Some(id) = id
                {
                    self.show_beside(&env_path, id, window, cx);
                }
                Reply::ok(format!("opened {arg}{where_}"))
            }
            "open" => {
                let path = PathBuf::from(&arg);
                if crate::explorer::file_kind(&path) == crate::explorer::FileKind::External {
                    cx.open_with_system(&path);
                    // l10n: CLI reply to `arakun <command>`, printed in a terminal.
                    return Reply::ok(format!("opened {arg} with the default app"));
                }
                let line = req.args.get(1).and_then(|n| n.parse::<usize>().ok());
                let id = self.open_doc_in(&env_path, TabKind::File { path }, !req.side, cx);
                if let (Some(id), Some(line)) = (id, line) {
                    self.reveal_line(&env_path, id, line, cx);
                }
                match id {
                    Some(id) if req.side => self.show_beside(&env_path, id, window, cx),
                    Some(_) => self.save(cx),
                    // l10n: CLI reply to `arakun <command>`, printed in a terminal.
                    None => return Reply::err("could not open the file"),
                }
                // l10n: CLI reply to `arakun <command>`, printed in a terminal.
                let at = line.map(|n| format!(" at line {n}")).unwrap_or_default();
                Reply::ok(format!("opened {arg}{at}{where_}"))
            }
            "run" => match self.run_in_terminal(&env_path, &arg, false, window, cx) {
                Some(i) => Reply::ok(format!(
                    // l10n: CLI reply to `arakun <command>`, printed in a terminal.
                    "running in terminal {n}{where_}; `arakun logs {n}` shows its output",
                    n = self
                        .find_env(&env_path)
                        .and_then(|e| e.terminals.get(i))
                        .map_or(i + 1, |t| t.number)
                )),
                // l10n: CLI reply to `arakun <command>`, printed in a terminal.
                None => Reply::err("could not start a terminal"),
            },
            "logs" => {
                let lines = arg.parse().unwrap_or(control::LOG_LINES);
                let which = req.args.get(1).map_or("", String::as_str);
                let one = req.args.get(2).is_some_and(|a| a == "one");
                self.terminal_logs(&env_path, which, lines, one, &place, cx)
            }
            // `arakun check --set <command>`: the project's check from now on.
            "check" if !arg.is_empty() => {
                let Some(pi) = self
                    .projects
                    .iter()
                    .position(|p| p.env_index(&env_path).is_some())
                else {
                    // l10n: CLI reply to `arakun <command>`, printed in a terminal.
                    return Reply::err("no project here");
                };
                self.projects[pi].check = Some(arg.clone());
                self.projects[pi].check_declined = false;
                self.save(cx);
                // l10n: CLI reply to `arakun <command>`, printed in a terminal.
                Reply::ok(format!("check for {}: {arg}", self.projects[pi].name))
            }
            // `arakun check` runs the command itself; it only needs to know which.
            "check" => match self.project_of_env(&env_path).and_then(|p| p.check.clone()) {
                Some(command) => Reply::ok(format!("{}\n{command}", env_path.display())),
                None => Reply::err(format!(
                    // l10n: CLI reply to `arakun <command>`, printed in a terminal.
                    "{place} has no check command; set one with \"Check command…\" in the project's menu"
                )),
            },
            "notify" => {
                self.notify(
                    AlertKind::Info,
                    &format!("Arakun · {place}"),
                    &arg,
                    None,
                    cx,
                );
                Reply::ok("")
            }
            "feedback" => self.agent_feedback(&req, &env_path, cx),
            // l10n: CLI reply to `arakun <command>`, printed in a terminal.
            other => Reply::err(format!("unknown command `{other}` (see arakun help)")),
        }
    }

    /// `arakun feedback`: sends an agent's report to the Arakun team and tells
    /// the user in a notice. The checks are in `surveys::agent`.
    fn agent_feedback(&mut self, req: &Request, env_path: &Path, cx: &mut Context<Self>) -> Reply {
        use crate::surveys::{agent, ids, send, store};
        let [kind, text, name] = req.args.as_slice() else {
            // l10n: CLI reply to `arakun <command>`, printed in a terminal.
            return Reply::err("usage: arakun feedback --kind <bug|feature|ux|other> <text…|->");
        };
        let survey = store::builtin(&ids::AGENT);
        let prepared = match agent::agent_feedback(
            &survey,
            kind,
            text,
            name,
            env_path,
            Instant::now(),
            &mut self.feedback_limits,
            || crate::telemetry::feedback_allowed(crate::telemetry::Source::Agent),
        ) {
            Ok(p) => p,
            Err(e) => return Reply::err(e),
        };
        let extra = [("agent", prepared.agent.clone().into())];
        if let Err(refused) = send::submit(
            &survey,
            &prepared.answers,
            crate::telemetry::Source::Agent,
            &extra,
        ) {
            return Reply::err(refused.to_string());
        }
        self.feedback_limits.record(env_path, Instant::now());
        self.notify_full(
            AlertKind::Info,
            &t!(
                "control-feedback-sent",
                agent = agent_label(&prepared.agent)
            ),
            &prepared.first_line,
            &prepared.text,
            None,
            None,
            "",
            cx,
        );
        // l10n: CLI reply to `arakun <command>`, printed in a terminal.
        Reply::ok("sent to the Arakun team")
    }

    /// `arakun run --ready/--port`: starts the command like `arakun run`, then
    /// answers once it is up, or with its output when it exits first or the
    /// time runs out.
    fn run_and_wait(
        &mut self,
        req: Request,
        wait: ReadyWait,
        done: oneshot::Sender<Reply>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(env_path) = self.command_env(&req) else {
            // l10n: CLI reply to `arakun <command>`, printed in a terminal.
            let _ = done.send(Reply::err("no project is open in arakun"));
            return;
        };
        let command = req.args.first().cloned().unwrap_or_default();
        if let Err(e) = crate::agent::secret::refuse_handle(&command) {
            let _ = done.send(Reply::err(e));
            return;
        }
        // Otherwise an old server on the port would pass for the new one.
        if let Some(port) = wait.port
            && port_open(port)
        {
            let _ = done.send(Reply::err(format!(
                // l10n: CLI reply to `arakun <command>`, printed in a terminal.
                "port {port} already answers, before `{command}` started; is a server already running? \
                 `arakun logs` lists the terminals"
            )));
            return;
        }
        let visible = self.has_projects() && self.env().path == env_path;
        let where_ = if visible {
            String::new()
        } else {
            // l10n: CLI reply to `arakun <command>`, printed in a terminal.
            format!(" in {} (not on screen)", self.env_label(&env_path))
        };
        let terminal = self
            .run_in_terminal(&env_path, &command, false, window, cx)
            .and_then(|i| {
                let tab = self.find_env(&env_path)?.terminals.get(i)?;
                Some((tab.number, tab.terminal.downgrade()))
            });
        let Some((n, terminal)) = terminal else {
            // l10n: CLI reply to `arakun <command>`, printed in a terminal.
            let _ = done.send(Reply::err("could not start a terminal"));
            return;
        };
        cx.spawn_in(window, async move |_, cx| {
            let start = Instant::now();
            let mut port_up = wait.port.is_none();
            let reply = loop {
                let Ok(out) = terminal.read_with(cx, |t, _| t.recent_text(usize::MAX)) else {
                    // l10n: CLI reply to `arakun <command>`, printed in a terminal.
                    break Reply::err(format!("terminal {n} was closed before `{command}` was ready"));
                };
                if !port_up && let Some(port) = wait.port {
                    port_up = cx.background_executor().spawn(async move { port_open(port) }).await;
                }
                let elapsed = start.elapsed();
                match wait.progress(&out, port_up) {
                    Progress::Ready => {
                        break Reply::ok(with_tail(
                            format!(
                                // l10n: CLI reply to `arakun <command>`, printed in a terminal.
                                "ready after {:.1} s ({}), running in terminal {n}{where_}; `arakun logs {n}` shows more",
                                elapsed.as_secs_f32(),
                                wait.describe(),
                            ),
                            &out,
                            READY_TAIL,
                        ));
                    }
                    Progress::Exited(code) => {
                        break Reply::err(with_tail(
                            format!(
                                // l10n: CLI reply to `arakun <command>`, printed in a terminal.
                                "`{command}` exited with code {code} before it was ready ({})",
                                wait.missing(&out, port_up),
                            ),
                            &out,
                            FAIL_TAIL,
                        ));
                    }
                    Progress::Waiting if elapsed >= wait.timeout => {
                        break Reply::err(with_tail(
                            format!(
                                // l10n: CLI reply to `arakun <command>`, printed in a terminal.
                                "not ready after {} s ({}); `{command}` is still running in terminal {n}{where_}",
                                wait.timeout.as_secs(),
                                wait.missing(&out, port_up),
                            ),
                            &out,
                            FAIL_TAIL,
                        ));
                    }
                    Progress::Waiting => cx.background_executor().timer(READY_POLL).await,
                }
            };
            let _ = done.send(reply);
        })
        .detach();
    }

    /// `arakun logs`: the output of the dock terminal `which` (its number, or a
    /// word of its title or command), or the list of them when that is unclear.
    fn terminal_logs(
        &self,
        env_path: &Path,
        which: &str,
        lines: usize,
        one: bool,
        place: &str,
        cx: &App,
    ) -> Reply {
        let terminals = self
            .find_env(env_path)
            .map_or(&[][..], |e| &e.terminals[..]);
        let opened = self.find_env(env_path).map_or(0, |e| e.terminals_opened);
        if terminals.is_empty() {
            // l10n: CLI reply to `arakun <command>`, printed in a terminal.
            return Reply::err(format!("no terminals are open in {place}"));
        }
        let names: Vec<String> = terminals
            .iter()
            .map(|t| {
                let terminal = t.terminal.read(cx);
                let title = terminal.title();
                let Some(cmd) = &t.command else {
                    return title.to_string();
                };
                let state = match run_status(&terminal.recent_text(usize::MAX)) {
                    Some(code) => format!("exited {code}"),
                    None => "running".into(),
                };
                format!("{title} · {cmd}  ({state})")
            })
            .collect();
        let listing = || {
            // l10n: CLI reply to `arakun <command>`, printed in a terminal.
            let mut out = format!("{} terminals in {place}:\n", names.len());
            for (t, name) in terminals.iter().zip(&names) {
                out.push_str(&format!("  {}  {name}\n", t.number));
            }
            // l10n: CLI reply to `arakun <command>`, printed in a terminal.
            out.push_str("`arakun logs <number>` shows one.");
            out
        };
        let pick = if which.is_empty() {
            (names.len() == 1).then_some(0)
        } else if let Ok(n) = which.parse::<usize>() {
            match terminals.iter().position(|t| t.number == n) {
                Some(i) => Some(i),
                None if (1..=opened).contains(&n) => {
                    // l10n: CLI reply to `arakun <command>`, printed in a terminal.
                    return Reply::err(format!("terminal {n} was closed\n{}", listing()));
                }
                // l10n: CLI reply to `arakun <command>`, printed in a terminal.
                None => return Reply::err(format!("there is no terminal {n}\n{}", listing())),
            }
        } else {
            let needle = which.to_lowercase();
            let hits: Vec<usize> = (0..names.len())
                .filter(|&i| names[i].to_lowercase().contains(&needle))
                .collect();
            match hits[..] {
                [i] => Some(i),
                // l10n: CLI reply to `arakun <command>`, printed in a terminal.
                [] => return Reply::err(format!("no terminal matches `{which}`\n{}", listing())),
                _ => {
                    return Reply::err(format!(
                        // l10n: CLI reply to `arakun <command>`, printed in a terminal.
                        "more than one terminal matches `{which}`\n{}",
                        listing()
                    ));
                }
            }
        };
        match pick {
            Some(i) => Reply::ok(terminals[i].terminal.read(cx).recent_text(lines)),
            // `--until` needs one terminal to watch, not the list.
            // l10n: CLI reply to `arakun <command>`, printed in a terminal.
            None if one => Reply::err(format!("say which terminal to watch\n{}", listing())),
            None => Reply::ok(listing()),
        }
    }

    /// `arakun action`: runs one action of `crate::actions` for a command.
    /// It holds the reply itself, so asking a person first can answer later.
    fn action_command(
        &mut self,
        req: Request,
        done: oneshot::Sender<Reply>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let reply = match &req.action {
            Some(action) => {
                let env = self.action_env(&req, action);
                let result = act_from(action, &req.cwd).and_then(|act| {
                    let caller = Caller::Command {
                        sandboxed: req.sandboxed,
                    };
                    self.run_action(act, caller, env.clone()?, window, cx)
                });
                action_reply(&action.name, env.ok().flatten().as_deref(), result)
            }
            None => action_reply(
                "",
                None,
                // l10n: CLI reply to `arakun action`, printed in a terminal.
                Err(Refusal::BadArgument("say which action to run".into())),
            ),
        };
        let _ = done.send(reply);
    }

    /// The environment an action request names by its folder, else the one
    /// the command ran in.
    fn action_env(
        &self,
        req: &Request,
        action: &ActionRequest,
    ) -> Result<Option<PathBuf>, Refusal> {
        let Some(folder) = &action.env else {
            return Ok(self.command_env(req));
        };
        let path = req.cwd.join(folder);
        match self.env_for(&path) {
            Some(env) => Ok(Some(env)),
            None => Err(Refusal::NotFound(format!(
                // l10n: CLI reply to `arakun action`, printed in a terminal.
                "no environment at {}",
                path.display()
            ))),
        }
    }

    /// The environment a command acts on: the one its file (for `open`) or its
    /// directory belongs to, else the one on screen.
    pub(super) fn command_env(&self, req: &Request) -> Option<PathBuf> {
        let anchor = match req.cmd.as_str() {
            "open" => req
                .args
                .first()
                .map_or_else(|| req.cwd.clone(), PathBuf::from),
            _ => req.cwd.clone(),
        };
        self.env_for(&anchor)
            .or_else(|| self.env_for(&req.cwd))
            .or_else(|| self.has_projects().then(|| self.env().path.clone()))
    }

    /// The environment a path belongs to: the deepest one containing it.
    pub(super) fn env_for(&self, path: &Path) -> Option<PathBuf> {
        self.projects
            .iter()
            .flat_map(|p| &p.environments)
            .filter(|e| {
                path.starts_with(&e.path)
                    || crate::platform::canonicalize(&e.path)
                        .is_ok_and(|real| path.starts_with(real))
            })
            .max_by_key(|e| e.path.as_os_str().len())
            .map(|e| e.path.clone())
    }

    pub(super) fn env_label(&self, env_path: &Path) -> String {
        self.projects
            .iter()
            .find_map(|p| {
                let e = p.environments.iter().find(|e| e.path == env_path)?;
                Some(if e.name == p.name {
                    p.name.to_string()
                } else {
                    format!("{} / {}", p.name, e.name)
                })
            })
            .unwrap_or_else(|| env_path.display().to_string())
    }

    /// Puts tab `id` in the pane beside the active tab without moving the focus:
    /// a new split, or in place of the pane next to the focused one.
    pub(super) fn show_beside(
        &mut self,
        env_path: &Path,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The window has one split, for the environment on screen.
        if !self.has_projects() || self.env().path != env_path {
            return;
        }
        if !self.strip.show_beside(id) {
            return;
        }
        self.ensure_active_live(window, cx);
        self.ensure_active_browser(false, window, cx);
        self.save(cx);
        cx.notify();
    }

    /// `arakun <dir>`: switches to the environment holding `dir`, or adds it as a project.
    fn add_or_show(&mut self, dir: &Path, window: &mut Window, cx: &mut Context<Self>) -> Reply {
        if !dir.is_dir() {
            // l10n: CLI reply to `arakun <command>`, printed in a terminal.
            return Reply::err(format!("not a directory: {}", dir.display()));
        }
        let found = self.env_for(dir).and_then(|env_path| {
            self.projects.iter().enumerate().find_map(|(pi, p)| {
                let ei = p.env_index(&env_path)?;
                Some((pi, ei))
            })
        });
        let reply = match found {
            Some((pi, ei)) => {
                self.select_env(pi, ei, window, cx);
                Reply::ok(format!(
                    "showing {}",
                    self.env_label(&self.env().path.clone())
                ))
            }
            None => {
                self.add_project(dir.to_path_buf(), window, cx);
                Reply::ok(format!("added {}", dir.display()))
            }
        };
        crate::background::show(window);
        reply
    }

    /// `arakun artifact url <file>`: where this app serves the artifact. Only
    /// for a page of an environment that is open here.
    fn artifact_url(&self, req: &Request) -> Reply {
        let (Some("url"), Some(file)) = (
            req.args.first().map(String::as_str),
            req.args.get(1).map(PathBuf::from),
        ) else {
            // l10n: CLI reply to `arakun <command>`, printed in a terminal.
            return Reply::err("usage: arakun artifact url <file.html>");
        };
        let Some(env) = self.env_for(&file) else {
            return Reply::err(format!(
                // l10n: CLI reply to `arakun <command>`, printed in a terminal.
                "{} is not in a project that is open in Arakun",
                file.display()
            ));
        };
        match crate::artifacts::url(&env, &file) {
            Ok(url) => Reply::ok(url),
            Err(e) => Reply::err(e),
        }
    }

    fn listing(&self) -> String {
        let mut out = String::new();
        for (pi, p) in self.projects.iter().enumerate() {
            for (ei, e) in p.environments.iter().enumerate() {
                let shown = pi == self.active_project && ei == p.active_env;
                let count = |st: Status| e.sessions.iter().filter(|s| s.status == st).count();
                let mut state = Vec::new();
                for (n, label) in [
                    (count(Status::Working), "working"),
                    // l10n: CLI reply to `arakun <command>`, printed in a terminal.
                    (count(Status::NeedsInput), "needs input"),
                ] {
                    if n > 0 {
                        state.push(format!("{n} {label}"));
                    }
                }
                let sessions = match e.sessions.len() {
                    // l10n: CLI reply to `arakun <command>`, printed in a terminal.
                    0 => "no sessions".to_string(),
                    1 => "1 session".to_string(),
                    n => format!("{n} sessions"),
                };
                let state = if state.is_empty() {
                    String::new()
                } else {
                    format!(" ({})", state.join(", "))
                };
                out.push_str(&format!(
                    "{} {}  [{}]  {}  {sessions}{state}\n",
                    if shown { "*" } else { " " },
                    self.env_label(&e.path),
                    e.branch,
                    e.path.display(),
                ));
            }
        }
        if out.is_empty() {
            // l10n: CLI reply to `arakun <command>`, printed in a terminal.
            out.push_str("no projects\n");
        }
        out.trim_end().to_string()
    }
}

const READY_POLL: Duration = Duration::from_millis(250);
/// Output lines shown when the command is up (enough for the URL a dev server
/// prints), and when it is not.
const READY_TAIL: usize = 15;
const FAIL_TAIL: usize = 40;

/// What `arakun run --ready/--port` waits for.
#[derive(Debug, PartialEq)]
struct ReadyWait {
    text: Option<String>,
    port: Option<u16>,
    timeout: Duration,
}

#[derive(Debug, PartialEq)]
enum Progress {
    Ready,
    Exited(i32),
    Waiting,
}

impl ReadyWait {
    /// From `[command, text, port, secs]`; `None` when there is nothing to wait for.
    fn parse(args: &[String]) -> Option<Self> {
        let text = args.get(1).filter(|s| !s.is_empty()).cloned();
        let port = args.get(2).and_then(|p| p.parse().ok()).filter(|p| *p > 0);
        if text.is_none() && port.is_none() {
            return None;
        }
        let secs = args
            .get(3)
            .and_then(|s| s.parse().ok())
            .unwrap_or(control::RUN_WAIT);
        Some(Self {
            text,
            port,
            timeout: Duration::from_secs(secs.clamp(1, control::MAX_RUN_WAIT)),
        })
    }

    fn saw_text(&self, out: &str) -> bool {
        self.text
            .as_ref()
            .is_none_or(|t| out.to_lowercase().contains(&t.to_lowercase()))
    }

    /// Ready once every condition holds; a command that ends first has failed,
    /// whatever its code.
    fn progress(&self, out: &str, port_up: bool) -> Progress {
        if port_up && self.saw_text(out) {
            return Progress::Ready;
        }
        match run_status(out) {
            Some(code) => Progress::Exited(code),
            None => Progress::Waiting,
        }
    }

    fn describe(&self) -> String {
        let mut what = Vec::new();
        if let Some(t) = &self.text {
            // l10n: CLI reply to `arakun <command>`, printed in a terminal.
            what.push(format!("output showed \"{t}\""));
        }
        if let Some(p) = self.port {
            // l10n: CLI reply to `arakun <command>`, printed in a terminal.
            what.push(format!("port {p} answers"));
        }
        what.join(", ")
    }

    fn missing(&self, out: &str, port_up: bool) -> String {
        let mut what = Vec::new();
        if let Some(t) = self.text.as_ref().filter(|_| !self.saw_text(out)) {
            // l10n: CLI reply to `arakun <command>`, printed in a terminal.
            what.push(format!("output never showed \"{t}\""));
        }
        if let Some(p) = self.port.filter(|_| !port_up) {
            // l10n: CLI reply to `arakun <command>`, printed in a terminal.
            what.push(format!("port {p} never answered"));
        }
        what.join(", ")
    }
}

/// Something accepts connections on `port` here, over IPv4 or IPv6 (dev
/// servers often listen on only one of them).
pub(super) fn port_open(port: u16) -> bool {
    use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
    [
        SocketAddr::from((Ipv4Addr::LOCALHOST, port)),
        SocketAddr::from((Ipv6Addr::LOCALHOST, port)),
    ]
    .iter()
    .any(|addr| TcpStream::connect_timeout(addr, Duration::from_millis(300)).is_ok())
}

fn tail(out: &str, lines: usize) -> String {
    let all: Vec<&str> = out.lines().collect();
    all[all.len().saturating_sub(lines)..].join("\n")
}

/// `message`, then the last `lines` of `out` under it when there are any.
fn with_tail(message: String, out: &str, lines: usize) -> String {
    match tail(out, lines) {
        t if t.trim().is_empty() => message,
        t => format!("{message}\n{t}"),
    }
}

/// The code in the last `[exit N]` line `run_in_terminal` prints after its command.
fn run_status(output: &str) -> Option<i32> {
    output
        .lines()
        .rev()
        .find_map(|l| l.strip_prefix("[exit ")?.strip_suffix(']')?.parse().ok())
}

/// Whether a `run_in_terminal` command has ended and its terminal still waits
/// for Enter (nobody opened its shell): output nobody is using.
pub(super) fn run_waiting(output: &str) -> bool {
    output
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .is_some_and(|l| l.trim() == crate::platform::RUN_SHELL_HINT)
}

/// The name of an agent as the interface writes it: `Claude Code` for `claude`.
fn agent_label(id: &str) -> String {
    use crate::agent::AgentKind;
    [
        AgentKind::Claude,
        AgentKind::Droid,
        AgentKind::OpenCode,
        AgentKind::Codex,
        AgentKind::Devin,
        AgentKind::WorkersAi,
    ]
    .into_iter()
    .find(|k| k.id() == id)
    .map_or_else(
        || t!("control-feedback-an-agent").into(),
        |k| k.label().to_string(),
    )
}

/// `request_secret` from Arakun's MCP server: `[token, arguments]`. The chat
/// the token names shows the card; the reply is the outcome, never a value.
fn secret_command(req: &Request, done: oneshot::Sender<Reply>, cx: &mut gpui::AsyncWindowContext) {
    use crate::agent::secret;
    let [token, args] = req.args.as_slice() else {
        // l10n: CLI reply to `arakun <command>`, printed in a terminal.
        let _ = done.send(Reply::err("usage: secret <token> <arguments>"));
        return;
    };
    let (token, args) = (token.clone(), args.clone());
    // Off the UI thread: a saved secret kept in a password manager is read
    // here, and unlocking it can take a while.
    let asked = cx.background_executor().spawn(async move {
        serde_json::from_str(&args)
            // l10n: CLI reply to `arakun <command>`, printed in a terminal.
            .map_err(|e| format!("bad arguments: {e}"))
            .and_then(|args| secret::call(&token, &args))
    });
    cx.spawn(async move |_| {
        let reply = match asked.await {
            Ok(secret::Answer::Now(v)) => Reply::ok(v.to_string()),
            Ok(secret::Answer::Later(outcome)) => {
                let outcome = outcome
                    .await
                    .unwrap_or(secret::Outcome::Cancelled(secret::Why::Closed));
                Reply::ok(outcome.to_json().to_string())
            }
            Err(e) => Reply::err(e),
        };
        let _ = done.send(reply);
    })
    .detach();
}

/// Arguments that name something in the window, which the command line
/// can't give yet.
fn names_a_window_object(kind: ArgKind) -> bool {
    !matches!(
        kind,
        ArgKind::Number { .. } | ArgKind::Text | ArgKind::Url | ArgKind::Path | ArgKind::Line
    )
}

/// The act an action request names, from its `--<name> <value>` arguments.
/// A path is taken from `cwd`, where the command ran.
fn act_from(action: &ActionRequest, cwd: &Path) -> Result<Act, Refusal> {
    let Some(def) = actions::find(&action.name) else {
        return Err(Refusal::UnknownAction {
            name: action.name.clone(),
            suggest: actions::closest(&action.name),
        });
    };
    let given = |name: &str| {
        action
            .args
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    };
    if let Some((name, _)) = action
        .args
        .iter()
        .find(|(k, _)| !def.args.iter().any(|a| a.name == k))
    {
        return Err(Refusal::BadArgument(format!(
            // l10n: CLI reply to `arakun action`, printed in a terminal.
            "{} takes no --{name}",
            def.name
        )));
    }
    for arg in def.args {
        if names_a_window_object(arg.kind) && (arg.required || given(arg.name).is_some()) {
            return Err(Refusal::BadArgument(format!(
                // l10n: CLI reply to `arakun action`, printed in a terminal.
                "--{} of {} is not supported from the command line yet",
                arg.name, def.name
            )));
        }
        if arg.required && given(arg.name).is_none() {
            return Err(Refusal::BadArgument(format!(
                // l10n: CLI reply to `arakun action`, printed in a terminal.
                "{} needs --{}",
                def.name, arg.name
            )));
        }
    }
    let text = |name: &str| given(name).unwrap_or_default().to_string();
    let optional = |name: &str| given(name).map(str::to_string);
    // The numbered families run from 1 to 9.
    let small =
        |name: &str| actions::number(def, name, given(name).unwrap_or_default()).map(|n| n as u8);
    let line = match given("line") {
        None => None,
        Some(value) => match value.trim().parse::<u32>() {
            Ok(n) if n > 0 => Some(n),
            _ => {
                return Err(Refusal::BadArgument(format!(
                    // l10n: CLI reply to `arakun action`, printed in a terminal.
                    "--line of {} is a line number, not `{value}`",
                    def.name
                )));
            }
        },
    };
    Ok(match def.name {
        "open-palette" => Act::OpenPalette,
        "next-env" => Act::NextEnv,
        "prev-env" => Act::PrevEnv,
        "tab-back" => Act::TabBack,
        "tab-forward" => Act::TabForward,
        "toggle-sidebar" => Act::ToggleSidebar,
        "toggle-panel" => Act::TogglePanel,
        "toggle-subagents" => Act::ToggleSubagents,
        "search-session" => Act::SearchSession,
        "pinned" => Act::Pinned(small("n")?),
        "settings" => Act::Settings,
        "project-sessions" => Act::ProjectSessions(small("n")?),
        "new-session" => Act::NewSession,
        "new-env" => Act::NewEnv,
        "new-env-options" => Act::NewEnvOptions,
        "add-project" => Act::AddProject,
        "onboarding" => Act::Onboarding,
        "ask" => Act::Ask {
            prompt: text("prompt"),
            model: optional("model"),
            branch: optional("branch"),
        },
        "send" => Act::Send,
        "send-now" => Act::SendNow,
        "stop" => Act::Stop,
        "close-tab" => Act::CloseTab,
        "reopen-tab" => Act::ReopenTab,
        "next-tab" => Act::NextTab,
        "prev-tab" => Act::PrevTab,
        "select-tab" => Act::SelectTab(small("n")?),
        "move-tab-left" => Act::MoveTabLeft,
        "move-tab-right" => Act::MoveTabRight,
        "pin-tab" => Act::PinTab,
        "split-right" => Act::SplitRight,
        "split-down" => Act::SplitDown,
        "focus-prev-pane" => Act::FocusPrevPane,
        "focus-next-pane" => Act::FocusNextPane,
        "swap-panes" => Act::SwapPanes,
        "keep-diff" => Act::KeepDiff,
        "toggle-dock" => Act::ToggleDock,
        "new-terminal" => Act::NewTerminal,
        "new-browser" => Act::NewBrowser,
        "run-in-terminal" => Act::RunInTerminal(text("command")),
        "open-file" => Act::OpenFile {
            path: cwd.join(text("path")),
            line,
        },
        "open-url" => Act::OpenUrl(text("url")),
        // A run, which names a window object, was refused above.
        "open-runs" => Act::OpenRuns { id: None },
        "open-branches" => Act::OpenBranches,
        "reveal-branch" => Act::RevealBranch(text("branch")),
        "open-github" => Act::OpenGitHub,
        "open-memory" => Act::OpenMemory,
        #[cfg(feature = "canvas")]
        "open-canvas" => Act::OpenCanvas,
        #[cfg(feature = "canvas")]
        "canvas-open" => Act::CanvasOpen,
        "toggle-todo" => Act::ToggleTodo(u64::from(actions::number(def, "todo", &text("todo"))?)),
        "cloud-task" => Act::CloudTask,
        "pilot-connect" => Act::PilotConnect,
        "toggle-redacted" => Act::ToggleRedacted,
        "customize" => Act::Customize,
        "customize-sidebar" => Act::CustomizeSidebar,
        "zoom-in" => Act::ZoomIn,
        "zoom-out" => Act::ZoomOut,
        "zoom-reset" => Act::ZoomReset,
        "send-feedback" => Act::SendFeedback,
        "minimize-window" => Act::MinimizeWindow,
        "maximize-window" => Act::MaximizeWindow,
        "full-screen" => Act::FullScreen,
        "hide" => Act::Hide,
        "hide-others" => Act::HideOthers,
        "quit" => Act::Quit,
        // Only actions whose arguments name window objects are left, and
        // those were refused above; a test keeps it so.
        other => {
            return Err(Refusal::NotNow(format!(
                // l10n: CLI reply to `arakun action`, printed in a terminal.
                "{other} can't run from the command line yet"
            )));
        }
    })
}

/// What an action request answers: one line on what changed and the action
/// with its environment, or the refusal with its stable code.
fn action_reply(name: &str, env: Option<&Path>, result: Result<String, Refusal>) -> Reply {
    match result {
        Ok(message) => Reply {
            data: Some(Box::new(serde_json::json!({
                "action": name,
                "env": env.map(|p| p.display().to_string()),
            }))),
            ..Reply::ok(message)
        },
        Err(refusal) => Reply {
            code: Some(refusal.code().into()),
            ..Reply::err(refusal.to_string())
        },
    }
}

#[cfg(test)]
mod tests {
    use crate::actions::{ACTIONS, Act, ArgKind, Refusal};
    use crate::control::ActionRequest;

    fn action(name: &str, args: &[(&str, &str)]) -> ActionRequest {
        ActionRequest {
            name: name.into(),
            args: args
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            env: None,
        }
    }

    fn build(name: &str, args: &[(&str, &str)]) -> Result<Act, Refusal> {
        super::act_from(&action(name, args), std::path::Path::new("/p"))
    }

    #[test]
    fn an_action_request_builds_its_act() {
        assert_eq!(build("select-tab", &[("n", "3")]), Ok(Act::SelectTab(3)));
        assert_eq!(build("split-right", &[]), Ok(Act::SplitRight));
        assert_eq!(
            build("open-file", &[("path", "src/main.rs"), ("line", "7")]),
            Ok(Act::OpenFile {
                path: "/p/src/main.rs".into(),
                line: Some(7),
            })
        );
        assert_eq!(
            build("select-tab", &[("n", "10")]).unwrap_err().code(),
            "bad-argument"
        );
        assert_eq!(build("select-tab", &[]).unwrap_err().code(), "bad-argument");
        assert_eq!(
            build("split-right", &[("n", "1")]).unwrap_err().code(),
            "bad-argument"
        );
        match build("spilt-right", &[]) {
            Err(Refusal::UnknownAction { name, suggest }) => {
                assert_eq!(name, "spilt-right");
                assert_eq!(suggest.first(), Some(&"split-right"));
            }
            other => panic!("{other:?}"),
        }
        let object = build("open-pull", &[("pull", "o/r#1")]).unwrap_err();
        assert_eq!(object.code(), "bad-argument");
        assert!(
            object
                .to_string()
                .contains("not supported from the command line yet"),
            "{object}"
        );
    }

    /// A new action without a way in from the command line fails here.
    #[test]
    fn every_action_builds_or_says_its_argument_is_not_supported_yet() {
        for def in ACTIONS {
            let args: Vec<(&str, &str)> = def
                .args
                .iter()
                .map(|a| {
                    let value = match a.kind {
                        ArgKind::Number { .. } | ArgKind::Line => "1",
                        _ => "x",
                    };
                    (a.name, value)
                })
                .collect();
            let object = def.args.iter().any(|a| {
                !matches!(
                    a.kind,
                    ArgKind::Number { .. }
                        | ArgKind::Text
                        | ArgKind::Url
                        | ArgKind::Path
                        | ArgKind::Line
                )
            });
            match build(def.name, &args) {
                Ok(act) => assert!(!object && act.name() == def.name, "{}", def.name),
                Err(r) => assert!(
                    object
                        && r.to_string()
                            .contains("not supported from the command line yet"),
                    "{}: {r}",
                    def.name
                ),
            }
        }
    }

    #[test]
    fn an_action_reply_carries_its_code_and_data() {
        let env = std::path::Path::new("/p/env");
        let ok = super::action_reply("split-right", Some(env), Ok("split right".into()));
        assert!(ok.ok);
        assert_eq!(ok.code, None);
        assert_eq!(
            ok.data.as_deref(),
            Some(&serde_json::json!({"action": "split-right", "env": "/p/env"}))
        );
        let refused = super::action_reply("quit", None, Err(Refusal::NeedsApproval("ask".into())));
        assert!(!refused.ok);
        assert_eq!(refused.message, "ask");
        assert_eq!(refused.code.as_deref(), Some("needs-approval"));
    }

    #[test]
    fn agent_label_names_known_agents() {
        assert_eq!(super::agent_label("claude"), "Claude Code");
        assert_eq!(super::agent_label("codex"), "Codex");
        assert_eq!(super::agent_label("agent"), "An agent");
    }

    #[test]
    fn run_status_reads_the_last_exit_line() {
        assert_eq!(super::run_status("building\n"), None);
        assert_eq!(
            super::run_status("ok\n[exit 0]\nbanner\n$ make\n[exit 2]\nprompt"),
            Some(2)
        );
    }

    #[test]
    fn run_waiting_only_until_a_shell_opens() {
        let hint = crate::platform::RUN_SHELL_HINT;
        assert!(!super::run_waiting("building"));
        assert!(super::run_waiting(&format!("done\n[exit 0]\n{hint}\n\n")));
        assert!(!super::run_waiting(&format!(
            "done\n[exit 0]\n{hint}\nbanner\n$ "
        )));
    }

    #[test]
    fn run_waits_for_its_text_and_port() {
        use super::{Progress, ReadyWait};
        use std::time::Duration;
        let parse =
            |a: &[&str]| ReadyWait::parse(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(parse(&["make"]), None);
        assert_eq!(parse(&["make", "", "", ""]), None);
        let both = parse(&["vite", "local:", "5173", ""]).unwrap();
        assert_eq!(both.timeout, Duration::from_secs(crate::control::RUN_WAIT));
        assert_eq!(
            both.progress("  ➜  Local:   http://localhost:5173/", false),
            Progress::Waiting
        );
        assert_eq!(
            both.progress("  ➜  Local:   http://localhost:5173/", true),
            Progress::Ready
        );
        assert_eq!(both.progress("starting", true), Progress::Waiting);
        assert_eq!(
            both.progress("error: EADDRINUSE\n\n[exit 1]", false),
            Progress::Exited(1)
        );
        assert_eq!(
            both.missing("starting", true),
            "output never showed \"local:\""
        );
        assert_eq!(
            both.describe(),
            "output showed \"local:\", port 5173 answers"
        );
        let text = parse(&["make", "Done", "", "5"]).unwrap();
        assert_eq!(text.timeout, Duration::from_secs(5));
        assert_eq!(text.progress("Done\n\n[exit 0]", true), Progress::Ready);
        assert_eq!(
            text.progress("built\n\n[exit 0]", true),
            Progress::Exited(0)
        );
        assert_eq!(
            text.missing("built\n\n[exit 0]", true),
            "output never showed \"Done\""
        );
        assert_eq!(super::tail("a\nb\nc", 2), "b\nc");
        assert_eq!(super::with_tail("m".into(), "\n\n", 5), "m");
        assert_eq!(super::with_tail("m".into(), "a\nb", 1), "m\nb");
    }
}
