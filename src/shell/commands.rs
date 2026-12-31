//! What `arakun <command>` does in the window (see `crate::control`).

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use futures::StreamExt as _;
use futures::channel::oneshot;
use gpui::{App, Context, Window};
use serde::Serialize;

use super::Shell;
use crate::actions::{self, Act, Caller, Refusal};
use crate::agent::AgentKind;
use crate::control::{self, ActionRequest, Reply, Request};
use crate::github::pr::ItemRef;
use crate::island::AlertKind;
use crate::model::{Status, TabKind};
use crate::palette::item::Setting;
use crate::settings_registry;
use crate::sidebar::View;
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
                // It waits for the person's answer, so it replies on its own.
                if req.cmd == "marketplace" {
                    let _ = this.update_in(cx, |this, window, cx| {
                        this.marketplace_command(req, done, window, cx)
                    });
                    continue;
                }
                // It asks GitHub about every environment, so it answers later.
                if req.cmd == "clean" {
                    let _ = this.update_in(cx, |this, window, cx| {
                        this.clean_command(req, done, window, cx)
                    });
                    continue;
                }
                // An agent's change waits for a person's answer.
                if req.cmd == "automation" {
                    let _ = this.update_in(cx, |this, window, cx| {
                        this.automation_command(req, done, window, cx)
                    });
                    continue;
                }
                if req.cmd == "page" {
                    let _ = this.update_in(cx, |this, window, cx| {
                        this.page_command(req, done, window, cx)
                    });
                    continue;
                }
                // A sandboxed agent's `arakun agent` is held to its own swarm
                // and project before anything acts on it.
                let req = if req.cmd == "agent" && req.sandboxed {
                    match this.update(cx, |this, cx| this.sandboxed_agent(req, cx)) {
                        Ok(Ok(req)) => req,
                        Ok(Err(why)) => {
                            let _ = done.send(Reply::err(why));
                            continue;
                        }
                        Err(_) => {
                            // l10n: CLI reply to `arakun <command>`, printed in a terminal.
                            let _ = done.send(Reply::err("the window is gone"));
                            continue;
                        }
                    }
                } else {
                    req
                };
                // A new worktree is made off the window thread, so it answers later.
                if req.cmd == "agent"
                    && req.args.first().is_some_and(|a| a == "new")
                    && req.args.get(8).is_some_and(|w| w == "worktree")
                {
                    let _ = this.update_in(cx, |this, window, cx| {
                        this.agent_new_worktree(req, done, window, cx)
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
            if req.args.first().is_some_and(|a| a == "json") {
                let listing = self.window_listing(cx);
                return Reply::ok(serde_json::to_string_pretty(&listing).unwrap_or_default());
            }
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
        #[cfg(feature = "bots")]
        if req.cmd == "bot" {
            return self.bot_command(&req.args, window, cx);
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
            "run" => match self.run_in_terminal_with_env(
                &env_path,
                &arg,
                req.held.clone(),
                false,
                window,
                cx,
            ) {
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
            .run_in_terminal_with_env(&env_path, &command, req.held, false, window, cx)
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
                let listing = self.window_listing(cx);
                let env = match &action.env {
                    Some(named) => listing.env(named, &req.cwd).map(Some),
                    None => Ok(self.command_env(&req)),
                };
                let caller = Caller::Command {
                    sandboxed: req.sandboxed,
                };
                let session = req.args.first().filter(|s| !s.is_empty());
                let act = env
                    .clone()
                    .and_then(|env| act_from(action, &req.cwd, &listing, env.as_deref()));
                if let (Some(session), Ok(act)) = (session, &act)
                    && let Some(id) = self.automation_to_run(act, caller, cx)
                {
                    let ran = self.run_by_command(id, None, Some(session.clone()), window, cx);
                    let name = action.name.clone();
                    let env = env.ok().flatten();
                    return self.reply_once_run(id, ran, name, env, done, cx);
                }
                let result = act.and_then(|act| {
                    let env = env.clone()?;
                    self.run_action(act, caller, env, window, cx)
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

    /// The window as `arakun ls --json` prints it and an action's arguments
    /// are looked up in. Tabs live in one strip for every environment, so
    /// each one lists its own; only the one on screen has a live split, and
    /// the others list the split they put aside, or the tab they show next.
    fn window_listing(&self, cx: &App) -> Listing {
        let shown = self.has_projects().then(|| self.env().path.clone());
        let strip = &self.strip;
        let active = strip.active().map(|t| t.id);
        let ci = self.ci.read(cx);
        let projects = self
            .projects
            .iter()
            .map(|p| ListedProject {
                name: p.name.to_string(),
                path: p.path.clone(),
                environments: p
                    .environments
                    .iter()
                    .map(|e| {
                        let on_screen = shown.as_deref() == Some(e.path.as_path());
                        let parked = strip.parked.get(&e.path);
                        let front = strip.front_of(&e.path).map(|i| strip.tabs[i].id);
                        let focus = if on_screen {
                            active
                        } else {
                            parked.map(|(_, focus)| *focus).or(front)
                        };
                        let panes: Vec<u64> = if on_screen {
                            strip
                                .panes()
                                .iter()
                                .map(|(i, _)| strip.tabs[*i].id)
                                .collect()
                        } else if let Some((split, focus)) = parked {
                            split
                                .slots()
                                .into_iter()
                                .map(|slot| slot.unwrap_or(*focus))
                                .collect()
                        } else {
                            front.into_iter().collect()
                        };
                        ListedEnv {
                            path: e.path.clone(),
                            label: self.env_label(&e.path),
                            branch: e.branch.to_string(),
                            shown: on_screen,
                            // A view works in no environment and follows the
                            // one on screen, so it is listed there.
                            tabs: strip
                                .tabs
                                .iter()
                                .filter(|t| t.is_in(&e.path) || (on_screen && t.env.is_none()))
                                .map(|t| ListedTab {
                                    id: t.id,
                                    kind: tab_kind(&t.kind),
                                    title: t.title.to_string(),
                                    focused: Some(t.id) == focus,
                                })
                                .collect(),
                            panes: panes
                                .into_iter()
                                .map(|tab| ListedPane {
                                    tab,
                                    focused: Some(tab) == focus,
                                })
                                .collect(),
                            sessions: e
                                .sessions
                                .iter()
                                .map(|s| ListedSession {
                                    id: s.id.to_string(),
                                    status: crate::phone::wire::status(s.status),
                                    title: s.title.to_string(),
                                })
                                .collect(),
                            real: crate::platform::canonicalize(&e.path).ok(),
                        }
                    })
                    .collect(),
                runs: ci
                    .repo(&p.path)
                    .map(|r| r.runs.iter().map(|run| run.id).collect())
                    .unwrap_or_default(),
            })
            .collect();
        Listing { projects }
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

    /// The environment a path belongs to: the deepest one containing it, unless
    /// a git repository of its own sits between them.
    pub(super) fn env_for(&self, path: &Path) -> Option<PathBuf> {
        self.projects
            .iter()
            .flat_map(|p| &p.environments)
            .filter(|e| {
                let real = crate::platform::canonicalize(&e.path).ok();
                [Some(e.path.as_path()), real.as_deref()]
                    .into_iter()
                    .flatten()
                    .any(|root| path.starts_with(root) && !has_nested_git(path, root))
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
        let args = serde_json::from_str(&args)
            // l10n: CLI reply to `arakun <command>`, printed in a terminal.
            .map_err(|e| format!("bad arguments: {e}"))?;
        secret::call(&token, &args)?.wait().await
    });
    cx.spawn(async move |_| {
        let reply = match asked.await {
            Ok(v) => Reply::ok(v.to_string()),
            Err(e) => Reply::err(e),
        };
        let _ = done.send(reply);
    })
    .detach();
}

/// Where `open-canvas` goes: a canvas by its id or its link, and a page and a
/// frame on it by id. A page or a frame needs the canvas, as ids are only
/// looked up in the open one.
#[cfg(feature = "canvas")]
fn canvas_at(
    canvas: Option<String>,
    page: Option<String>,
    frame: Option<String>,
) -> Result<Option<actions::CanvasAt>, Refusal> {
    let Some(canvas) = canvas.map(|c| c.trim().to_string()) else {
        if page.is_some() || frame.is_some() {
            return Err(Refusal::BadArgument(
                // l10n: CLI reply to `arakun action`, printed in a terminal.
                "open-canvas needs --canvas with --page or --frame".into(),
            ));
        }
        return Ok(None);
    };
    let base = arakun_canvas::client::base_url();
    let canvas = arakun_canvas::client::canvas_in(&canvas, &base)
        .map(str::to_string)
        .unwrap_or(canvas);
    if canvas.is_empty() || canvas.contains(['/', ' ']) {
        return Err(Refusal::BadArgument(format!(
            // l10n: CLI reply to `arakun action`, printed in a terminal.
            "--canvas of open-canvas is a canvas id or its link, not `{canvas}`; \
             arakun canvas open takes a name"
        )));
    }
    let id = |v: Option<String>| v.map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    Ok(Some(actions::CanvasAt {
        canvas,
        page: id(page),
        frame: id(frame),
    }))
}

/// The act an action request names, from its `--<name> <value>` arguments.
/// A path is taken from `cwd`, where the command ran; the objects of the
/// window are looked up in `window`, and a CI run in the project of `env`,
/// the environment the action is for.
fn act_from(
    action: &ActionRequest,
    cwd: &Path,
    window: &Listing,
    env: Option<&Path>,
) -> Result<Act, Refusal> {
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
    let named = |name: &str| given(name).unwrap_or_default();
    let pull = |name: &str| pull_named(def.name, name, named(name));
    let run = |name: &str, env: Option<&Path>| window.run(def.name, name, named(name), env);
    let automation = || actions::number(def, "automation", named("automation")).map(u64::from);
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
        "session-page-up" => Act::SessionPageUp,
        "session-page-down" => Act::SessionPageDown,
        "prev-prompt" => Act::PrevPrompt,
        "next-prompt" => Act::NextPrompt,
        "jump-to-latest" => Act::JumpToLatest,
        "pinned" => Act::Pinned(small("n")?),
        "settings" => Act::Settings,
        "open-setting" => Act::OpenSetting(setting_named(named("setting"))?.id),
        "select-project" => Act::SelectProject {
            path: window.project(named("project"), cwd)?,
        },
        "select-env" => Act::SelectEnv {
            env: window.env(named("env"), cwd)?,
        },
        "show-profile" => Act::ShowProfile(optional("profile")),
        "move-to-profile" => Act::MoveToProfile {
            path: window.project(named("project"), cwd)?,
            profile: optional("profile"),
        },
        "show-changes" => Act::ShowChanges,
        "open-session" => {
            let env = window.env(named("env"), cwd)?;
            Act::OpenSession {
                id: window.session(&env, named("session"))?.into(),
                env,
            }
        }
        "project-sessions" => Act::ProjectSessions(small("n")?),
        "new-session" => Act::NewSession,
        "new-chat" => Act::NewChat,
        "new-env" => Act::NewEnv,
        "new-env-options" => Act::NewEnvOptions,
        "add-project" => Act::AddProject,
        "clean-up" => Act::CleanUp,
        "onboarding" => Act::Onboarding,
        "more-agents" => Act::MoreAgents,
        "ask" => Act::Ask {
            prompt: text("prompt"),
            model: optional("model"),
            branch: optional("branch"),
        },
        "send" => Act::Send,
        "send-now" => Act::SendNow,
        "stop" => Act::Stop,
        "sign-in" => Act::SignIn(agent_named(named("agent"))?),
        "close-tab" => Act::CloseTab,
        "reopen-tab" => Act::ReopenTab,
        "next-tab" => Act::NextTab,
        "prev-tab" => Act::PrevTab,
        "select-tab" => Act::SelectTab(small("n")?),
        "move-tab-left" => Act::MoveTabLeft,
        "move-tab-right" => Act::MoveTabRight,
        "pin-tab" => Act::PinTab,
        "lead-swarm" => Act::LeadSwarm,
        "stop-swarm" => Act::StopSwarm,
        "split-right" => Act::SplitRight,
        "split-down" => Act::SplitDown,
        "focus-prev-pane" => Act::FocusPrevPane,
        "focus-next-pane" => Act::FocusNextPane,
        "swap-panes" => Act::SwapPanes,
        "keep-diff" => Act::KeepDiff,
        "toggle-authorship" => Act::ToggleAuthorship,
        "toggle-dock" => Act::ToggleDock,
        "new-terminal" => Act::NewTerminal,
        "new-browser" => Act::NewBrowser,
        "run-in-terminal" => Act::RunInTerminal(text("command")),
        "history-undo" => Act::HistoryUndo(actions::number(
            def,
            "entry",
            given("entry").unwrap_or_default(),
        )?),
        "history-restore" => Act::HistoryRestore(actions::number(
            def,
            "entry",
            given("entry").unwrap_or_default(),
        )?),
        "sync-base" => Act::SyncBase,
        "sync-base-start" => Act::SyncBaseStart,
        "land-branch" => Act::LandBranch(text("branch")),
        "open-file" => Act::OpenFile {
            path: cwd.join(text("path")),
            line,
        },
        "open-url" => Act::OpenUrl(text("url")),
        "open-view" => Act::OpenView(view_named(named("view"))?),
        // The Runs tab shows the project on screen, whatever `env` is.
        "open-runs" => Act::OpenRuns {
            id: match given("run") {
                Some(_) => Some(run("run", window.shown())?.1),
                None => None,
            },
        },
        "open-branches" => Act::OpenBranches,
        "reveal-branch" => Act::RevealBranch(text("branch")),
        "open-github" => Act::OpenGitHub,
        "open-memory" => Act::OpenMemory,
        #[cfg(feature = "canvas")]
        "open-canvas" => Act::OpenCanvas(canvas_at(
            optional("canvas"),
            optional("page"),
            optional("frame"),
        )?),
        #[cfg(feature = "canvas")]
        "canvas-open" => Act::CanvasOpen,
        #[cfg(feature = "bots")]
        "open-bot" => Act::OpenBot(text("bot")),
        #[cfg(feature = "bots")]
        "new-bot" => Act::NewBot,
        #[cfg(feature = "bots")]
        "new-bot-from-template" => Act::NewBotFromTemplate,
        "toggle-todo" => Act::ToggleTodo(u64::from(actions::number(def, "todo", &text("todo"))?)),
        "open-automation" => Act::OpenAutomation(automation()?),
        "run-automation" => Act::RunAutomation(automation()?),
        "toggle-automation" => Act::ToggleAutomation(automation()?),
        "remove-automation" => Act::RemoveAutomation(automation()?),
        "rerun-ci" => {
            let (root, id) = run("run", env)?;
            Act::RerunCi { root, id }
        }
        "fix-run" => {
            let (root, id) = run("run", env)?;
            Act::FixRun { root, id }
        }
        "open-pull" => Act::OpenPull(pull("pull")?),
        "merge-pull" => Act::MergePull {
            pull: pull("pull")?,
            head: text("head"),
        },
        "approve-pull" => Act::ApprovePull(pull("pull")?),
        "comment-pull" => Act::CommentPull(pull("pull")?),
        "review-pull" => Act::ReviewPull(pull("pull")?),
        "catch-up" => Act::CatchUp(pull("pull")?),
        "summarize" => Act::Summarize(pull("pull")?),
        "cloud-task" => Act::CloudTask,
        "pilot-connect" => Act::PilotConnect,
        "toggle-setting" => Act::ToggleSetting(switch_named(named("setting"))?),
        "toggle-redacted" => Act::ToggleRedacted,
        "customize" => Act::Customize,
        "customize-sidebar" => Act::CustomizeSidebar,
        "show-island" => Act::ShowIsland,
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
        // A test builds every action, so this is only a new one left out.
        other => {
            return Err(Refusal::NotNow(format!(
                // l10n: CLI reply to `arakun action`, printed in a terminal.
                "{other} can't run from the command line"
            )));
        }
    })
}

/// The window as a command sees it: what `arakun ls --json` prints, and
/// where an action's arguments find what they name.
#[derive(Debug, Default, Serialize)]
pub(super) struct Listing {
    pub projects: Vec<ListedProject>,
}

#[derive(Debug, Serialize)]
pub(super) struct ListedProject {
    pub name: String,
    #[serde(serialize_with = "path_text")]
    pub path: PathBuf,
    pub environments: Vec<ListedEnv>,
    /// The ids of the CI runs the window has read for the project.
    #[serde(skip)]
    pub runs: Vec<u64>,
}

#[derive(Debug, Serialize)]
pub(super) struct ListedEnv {
    #[serde(serialize_with = "path_text")]
    pub path: PathBuf,
    /// As `Shell::env_label` writes it, which an argument can name it by.
    pub label: String,
    pub branch: String,
    /// On screen.
    pub shown: bool,
    pub tabs: Vec<ListedTab>,
    /// In screen order.
    pub panes: Vec<ListedPane>,
    pub sessions: Vec<ListedSession>,
    /// The folder with links resolved, which a resolved path is under.
    #[serde(skip)]
    pub real: Option<PathBuf>,
}

#[derive(Debug, Serialize)]
pub(super) struct ListedTab {
    /// Lasts while Arakun runs; a tab gets a new one the next time.
    pub id: u64,
    pub kind: &'static str,
    pub title: String,
    /// The tab in the environment's focused pane.
    pub focused: bool,
}

#[derive(Debug, Serialize)]
pub(super) struct ListedPane {
    pub tab: u64,
    pub focused: bool,
}

#[derive(Debug, Serialize)]
pub(super) struct ListedSession {
    pub id: String,
    pub status: &'static str,
    pub title: String,
}

/// Paths as text, so one that isn't UTF-8 still lists.
fn path_text<S: serde::Serializer>(path: &Path, s: S) -> Result<S::Ok, S::Error> {
    s.collect_str(&path.display())
}

/// What a tab shows, for `ls --json`. The views each have a title of their own.
fn tab_kind(kind: &TabKind) -> &'static str {
    match kind {
        TabKind::NewSession => "new-session",
        TabKind::Session { .. } => "session",
        TabKind::Browser { .. } => "browser",
        TabKind::File { .. } => "file",
        TabKind::Diff { .. } | TabKind::EntryDiff { .. } => "diff",
        _ => "view",
    }
}

/// `path` with its `.` and `..` taken out, without asking the disk: an
/// environment's folder may be gone, or the path not made yet.
fn tidy(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

/// A folder an argument names. A relative one must exist: from inside an
/// environment, any made-up name would otherwise land in that environment,
/// so a mistyped label would act on the caller's own.
fn existing(cwd: &Path, value: &str) -> Option<PathBuf> {
    let path = Path::new(value.trim());
    if path.is_absolute() {
        return Some(path.to_path_buf());
    }
    let joined = cwd.join(path);
    joined.exists().then_some(joined)
}

/// "arakun / keen-coral", "arakun/keen-coral" and "Arakun/Keen-coral" are
/// one label.
fn same_label(label: &str, value: &str) -> bool {
    let squeeze = |s: &str| {
        s.split('/')
            .map(str::trim)
            .collect::<Vec<_>>()
            .join("/")
            .to_lowercase()
    };
    squeeze(label) == squeeze(value)
}

impl Listing {
    fn envs(&self) -> impl Iterator<Item = (&ListedProject, &ListedEnv)> {
        self.projects
            .iter()
            .flat_map(|p| p.environments.iter().map(move |e| (p, e)))
    }

    /// The environment on screen.
    fn shown(&self) -> Option<&Path> {
        self.envs()
            .find(|(_, e)| e.shown)
            .map(|(_, e)| e.path.as_path())
    }

    /// The deepest environment holding `path`.
    fn env_at(&self, path: &Path) -> Option<(&ListedProject, &ListedEnv)> {
        let real = crate::platform::canonicalize(path).ok();
        let path = tidy(path);
        self.envs()
            .filter(|(_, e)| {
                let holds = |p: &Path| {
                    p.starts_with(&e.path) || e.real.as_ref().is_some_and(|r| p.starts_with(r))
                };
                holds(&path) || real.as_deref().is_some_and(holds)
            })
            .max_by_key(|(_, e)| e.path.as_os_str().len())
    }

    /// An environment by its label, else by a folder in it (from `cwd`).
    /// The label goes first: it is what `arakun ls` prints, and a word like
    /// `arakun` is more often a label than a folder below `cwd`.
    fn env(&self, value: &str, cwd: &Path) -> Result<PathBuf, Refusal> {
        if self.projects.is_empty() {
            return Err(super::actions_run::no_project());
        }
        self.envs()
            .find(|(_, e)| same_label(&e.label, value))
            .or_else(|| self.env_at(&existing(cwd, value)?))
            .map(|(_, e)| e.path.clone())
            .ok_or_else(|| {
                Refusal::NotFound(format!(
                    // l10n: CLI reply to `arakun action`, printed in a terminal.
                    "no environment {value} in the window; `arakun ls` lists them"
                ))
            })
    }

    /// A project by its name, else by a folder in one of its environments.
    fn project(&self, value: &str, cwd: &Path) -> Result<PathBuf, Refusal> {
        if self.projects.is_empty() {
            return Err(super::actions_run::no_project());
        }
        self.projects
            .iter()
            .find(|p| p.name.eq_ignore_ascii_case(value.trim()))
            .or_else(|| self.env_at(&existing(cwd, value)?).map(|(p, _)| p))
            .map(|p| p.path.clone())
            .ok_or_else(|| {
                Refusal::NotFound(format!(
                    // l10n: CLI reply to `arakun action`, printed in a terminal.
                    "no project {value} in the window; `arakun ls` lists them"
                ))
            })
    }

    fn label(&self, env: &Path) -> String {
        self.envs()
            .find(|(_, e)| e.path == env)
            .map_or_else(|| env.display().to_string(), |(_, e)| e.label.clone())
    }

    /// Session `id` of environment `env`. One held by another environment
    /// says which, as session ids are unique across the window.
    fn session(&self, env: &Path, id: &str) -> Result<String, Refusal> {
        let id = id.trim();
        let holder = self
            .envs()
            .find(|(_, e)| e.sessions.iter().any(|s| s.id == id))
            .map(|(_, e)| e);
        match holder {
            Some(e) if e.path == env => Ok(id.to_string()),
            Some(e) => Err(Refusal::NotFound(format!(
                // l10n: CLI reply to `arakun action`, printed in a terminal.
                "session {id} in {}; it is in {}",
                self.label(env),
                e.label
            ))),
            None => Err(Refusal::NotFound(format!(
                // l10n: CLI reply to `arakun action`, printed in a terminal.
                "session {id} in {}",
                self.label(env)
            ))),
        }
    }

    /// CI run `value` (argument `arg` of `action`) of the project holding
    /// `env`, with that project's folder.
    fn run(
        &self,
        action: &str,
        arg: &str,
        value: &str,
        env: Option<&Path>,
    ) -> Result<(PathBuf, u64), Refusal> {
        let Ok(id) = value.trim().parse::<u64>() else {
            return Err(Refusal::BadArgument(format!(
                // l10n: CLI reply to `arakun action`, printed in a terminal.
                "--{arg} of {action} is a CI run's id, a number as `gh run list` shows, not `{value}`"
            )));
        };
        let Some((project, _)) = env.and_then(|env| self.envs().find(|(_, e)| e.path == env))
        else {
            return Err(super::actions_run::no_project());
        };
        if !project.runs.contains(&id) {
            return Err(Refusal::NotFound(format!(
                // l10n: CLI reply to `arakun action`, printed in a terminal.
                "run {id} in {}; its Runs tab lists the runs Arakun has read",
                project.name
            )));
        }
        Ok((project.path.clone(), id))
    }
}

/// A pull request as `owner/name#number`.
fn pull_named(action: &str, arg: &str, value: &str) -> Result<ItemRef, Refusal> {
    ItemRef::parse(value).ok_or_else(|| {
        Refusal::BadArgument(format!(
            // l10n: CLI reply to `arakun action`, printed in a terminal.
            "--{arg} of {action} is a pull request as owner/name#number, not `{value}`"
        ))
    })
}

/// A sidebar view by the name it shows, its English name or the one
/// `sidebar.json` keeps (`extensions` for the Marketplace), in any case.
fn view_named(value: &str) -> Result<View, Refusal> {
    let value = value.trim();
    View::ALL
        .iter()
        .copied()
        .find(|v| v.id().eq_ignore_ascii_case(value) || v.label().eq_ignore_ascii_case(value))
        .or_else(|| {
            serde_json::from_value(serde_json::Value::String(value.to_ascii_lowercase())).ok()
        })
        .ok_or_else(|| {
            Refusal::NotFound(format!(
                // l10n: CLI reply to `arakun action`, printed in a terminal.
                "no view {value} in the window; the sidebar shows their names"
            ))
        })
}

/// A row of Settings by its id (`set-language`), or the id without `set-`.
fn setting_named(value: &str) -> Result<&'static settings_registry::Entry, Refusal> {
    let value = value.trim().to_ascii_lowercase();
    settings_registry::ALL
        .iter()
        .filter(|e| e.available())
        .find(|e| e.key == value || e.key.strip_prefix("set-") == Some(value.as_str()))
        .ok_or_else(|| {
            Refusal::NotFound(format!(
                // l10n: CLI reply to `arakun action`, printed in a terminal.
                "no setting {value} in the window; docs/actions.md says where the ids are"
            ))
        })
}

/// A setting that turns on and off: a switch of Settings, or `glass`.
fn switch_named(value: &str) -> Result<Setting, Refusal> {
    if value.trim().eq_ignore_ascii_case("glass") {
        return Ok(Setting::Glass);
    }
    let entry = setting_named(value)?;
    if entry.switch.is_none() {
        return Err(Refusal::BadArgument(format!(
            // l10n: CLI reply to `arakun action`, printed in a terminal.
            "{} is not a switch; open-setting opens it",
            entry.key
        )));
    }
    Ok(Setting::Row(entry.id))
}

fn agent_named(value: &str) -> Result<AgentKind, Refusal> {
    AgentKind::parse(value.trim()).ok_or_else(|| {
        let known: Vec<&str> = AgentKind::all().iter().map(|k| k.id()).collect();
        Refusal::NotFound(format!(
            // l10n: CLI reply to `arakun action`, printed in a terminal.
            "no agent {value}; Arakun knows {}",
            known.join(", ")
        ))
    })
}

/// What an action request answers: one line on what changed and the action
/// with its environment, or the refusal with its stable code.
pub(super) fn action_reply(
    name: &str,
    env: Option<&Path>,
    result: Result<String, Refusal>,
) -> Reply {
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

/// Whether a directory below `ancestor`, up to and including `path`, has its own
/// `.git` (a folder, or a file for a worktree). Such a repository is its own
/// project, so an environment registered above it, like `$HOME`, must not claim it.
/// `ancestor` itself is not checked: it is the environment's own root. A worktree
/// of the ancestor's own repository (agents keep theirs inside the project, its
/// `.git` file pointing into the ancestor's `.git/worktrees`) is still the same
/// project.
fn has_nested_git(path: &Path, ancestor: &Path) -> bool {
    let own = ancestor.join(".git").join("worktrees");
    path.ancestors()
        .take_while(|dir| *dir != ancestor)
        .any(|dir| {
            let git = dir.join(".git");
            if git.is_file() {
                let pointer = std::fs::read_to_string(&git).unwrap_or_default();
                let target = pointer.trim().strip_prefix("gitdir:").map(str::trim);
                return !target.is_some_and(|t| Path::new(t).starts_with(&own));
            }
            git.exists()
        })
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::{
        ListedEnv, ListedPane, ListedProject, ListedSession, ListedTab, Listing, existing,
        has_nested_git,
    };
    use crate::actions::{ACTIONS, Act, ArgKind, Refusal};
    use crate::control::ActionRequest;
    use crate::github::pr::{ItemKind, ItemRef};
    use crate::sidebar::View;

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

    fn env(path: &str, label: &str, shown: bool, sessions: &[&str]) -> ListedEnv {
        ListedEnv {
            path: path.into(),
            label: label.into(),
            branch: "main".into(),
            shown,
            tabs: Vec::new(),
            panes: Vec::new(),
            sessions: sessions
                .iter()
                .map(|id| ListedSession {
                    id: id.to_string(),
                    status: "idle",
                    title: format!("session {id}"),
                })
                .collect(),
            real: None,
        }
    }

    /// One project with its checkout on screen and one worktree.
    fn window() -> Listing {
        Listing {
            projects: vec![ListedProject {
                name: "arakun".into(),
                path: CHECKOUT.into(),
                environments: vec![
                    env(CHECKOUT, "arakun", true, &["s1"]),
                    env(WORKTREE, "arakun / keen-coral", false, &["s2"]),
                ],
                runs: vec![77],
            }],
        }
    }

    // Absolute on each system: a folder name is looked up as a path only
    // when it is absolute, and `/w` is not on Windows.
    #[cfg(unix)]
    const CHECKOUT: &str = "/w/arakun";
    #[cfg(unix)]
    const WORKTREE: &str = "/w/envs/keen-coral";
    #[cfg(windows)]
    const CHECKOUT: &str = "C:/w/arakun";
    #[cfg(windows)]
    const WORKTREE: &str = "C:/w/envs/keen-coral";

    fn build_in(window: &Listing, name: &str, args: &[(&str, &str)]) -> Result<Act, Refusal> {
        super::act_from(
            &action(name, args),
            Path::new("/p"),
            window,
            Some(Path::new(CHECKOUT)),
        )
    }

    fn build(name: &str, args: &[(&str, &str)]) -> Result<Act, Refusal> {
        build_in(&window(), name, args)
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
    }

    #[cfg(feature = "canvas")]
    #[test]
    fn open_canvas_takes_a_canvas_and_where_on_it() {
        use crate::actions::CanvasAt;
        assert_eq!(build("open-canvas", &[]), Ok(Act::OpenCanvas(None)));
        assert_eq!(
            build("open-canvas", &[("canvas", "cv1"), ("frame", "f3")]),
            Ok(Act::OpenCanvas(Some(CanvasAt {
                canvas: "cv1".into(),
                page: None,
                frame: Some("f3".into()),
            })))
        );
        let link = format!("{}/cv1", arakun_canvas::client::base_url());
        assert_eq!(
            build("open-canvas", &[("canvas", &link), ("page", "p2")]),
            Ok(Act::OpenCanvas(Some(CanvasAt {
                canvas: "cv1".into(),
                page: Some("p2".into()),
                frame: None,
            })))
        );
        for args in [
            &[("frame", "f3")][..],
            &[("page", "p2")],
            &[("canvas", "Demo App")],
            &[("canvas", "https://example.com/a/b")],
        ] {
            let refused = build("open-canvas", args).unwrap_err();
            assert_eq!(refused.code(), "bad-argument", "{args:?}");
        }
    }

    #[test]
    fn an_environment_is_named_by_its_folder_or_its_label() {
        let w = window();
        let at = |value: &str, cwd: &str| w.env(value, Path::new(cwd));
        assert_eq!(at(WORKTREE, "/"), Ok(PathBuf::from(WORKTREE)));
        assert_eq!(
            at(&format!("{WORKTREE}/src/main.rs"), "/"),
            Ok(PathBuf::from(WORKTREE))
        );
        // A relative name that is no folder is a mistyped label, not the
        // caller's own environment.
        let typo = at("arakun/keen-corla", WORKTREE).unwrap_err();
        assert_eq!(typo.code(), "not-found");
        let here = std::env::current_dir().unwrap();
        assert_eq!(existing(&here, "src"), Some(here.join("src")));
        assert_eq!(existing(&here, "no-such-folder"), None);
        assert_eq!(at("arakun / keen-coral", "/"), Ok(PathBuf::from(WORKTREE)));
        assert_eq!(at("arakun/keen-coral", "/"), Ok(PathBuf::from(WORKTREE)));
        assert_eq!(at("arakun", "/"), Ok(PathBuf::from(CHECKOUT)));
        let gone = at("arakun/nope", "/").unwrap_err();
        assert_eq!(gone.code(), "not-found");
        assert!(gone.to_string().contains("arakun/nope"), "{gone}");
        assert_eq!(
            build("select-env", &[("env", "arakun/keen-coral")]),
            Ok(Act::SelectEnv {
                env: WORKTREE.into()
            })
        );
    }

    #[test]
    fn with_no_project_open_an_environment_is_not_now() {
        let none = Listing::default();
        let refused = none.env("arakun", Path::new("/")).unwrap_err();
        assert_eq!(refused.code(), "not-now");
        assert!(refused.to_string().contains("no project"), "{refused}");
        let refused = build_in(&none, "select-env", &[("env", "arakun")]).unwrap_err();
        assert_eq!(refused.code(), "not-now");
    }

    #[test]
    fn projects_sessions_and_runs_are_looked_up_in_the_window() {
        assert_eq!(
            build("select-project", &[("project", "Arakun")]),
            Ok(Act::SelectProject {
                path: CHECKOUT.into()
            })
        );
        assert_eq!(
            build("select-project", &[("project", WORKTREE)]),
            Ok(Act::SelectProject {
                path: CHECKOUT.into()
            })
        );
        assert_eq!(
            build("select-project", &[("project", "other")])
                .unwrap_err()
                .code(),
            "not-found"
        );
        assert_eq!(
            build(
                "open-session",
                &[("env", "arakun/keen-coral"), ("session", "s2")]
            ),
            Ok(Act::OpenSession {
                env: WORKTREE.into(),
                id: "s2".into(),
            })
        );
        let elsewhere = build("open-session", &[("env", "arakun"), ("session", "s2")]).unwrap_err();
        assert_eq!(elsewhere.code(), "not-found");
        assert!(
            elsewhere.to_string().contains("arakun / keen-coral"),
            "{elsewhere}"
        );
        assert_eq!(
            build("rerun-ci", &[("run", "77")]),
            Ok(Act::RerunCi {
                root: CHECKOUT.into(),
                id: 77,
            })
        );
        assert_eq!(
            build("open-runs", &[("run", "77")]),
            Ok(Act::OpenRuns { id: Some(77) })
        );
        assert_eq!(build("open-runs", &[]), Ok(Act::OpenRuns { id: None }));
        let unknown = build("fix-run", &[("run", "78")]).unwrap_err();
        assert_eq!(unknown.code(), "not-found");
        assert!(unknown.to_string().contains("78"), "{unknown}");
        assert_eq!(
            build("fix-run", &[("run", "latest")]).unwrap_err().code(),
            "bad-argument"
        );
    }

    #[test]
    fn a_pull_is_owner_name_and_number() {
        assert_eq!(
            build("open-pull", &[("pull", "ArakunAI/arakun#12")]),
            Ok(Act::OpenPull(ItemRef {
                repo: "ArakunAI/arakun".into(),
                number: 12,
                kind: ItemKind::Pull,
            }))
        );
        for bad in ["ArakunAI/arakun", "#12", "arakun#12"] {
            let refused = build("open-pull", &[("pull", bad)]).unwrap_err();
            assert_eq!(refused.code(), "bad-argument", "{bad}");
            assert!(
                refused.to_string().contains("owner/name#number"),
                "{refused}"
            );
        }
    }

    #[test]
    fn a_view_goes_by_its_shown_or_its_stored_name() {
        let view = |v: &str| build("open-view", &[("view", v)]);
        assert_eq!(view("Marketplace"), Ok(Act::OpenView(View::Marketplace)));
        assert_eq!(view("extensions"), Ok(Act::OpenView(View::Marketplace)));
        assert_eq!(view("github"), Ok(Act::OpenView(View::GitHub)));
        assert_eq!(view("RUNS"), Ok(Act::OpenView(View::Runs)));
        assert_eq!(view("isometric"), Ok(Act::OpenView(View::Artifacts)));
        assert_eq!(view("nope").unwrap_err().code(), "not-found");
    }

    #[test]
    fn settings_and_agents_go_by_their_ids() {
        use crate::palette::item::Setting;
        use crate::settings_registry::Id;
        assert_eq!(
            build("open-setting", &[("setting", "set-language")]),
            Ok(Act::OpenSetting(Id::Language))
        );
        assert_eq!(
            build("open-setting", &[("setting", "language")]),
            Ok(Act::OpenSetting(Id::Language))
        );
        assert_eq!(
            build("toggle-setting", &[("setting", "glass")]),
            Ok(Act::ToggleSetting(Setting::Glass))
        );
        assert_eq!(
            build("toggle-setting", &[("setting", "set-language")])
                .unwrap_err()
                .code(),
            "bad-argument"
        );
        assert_eq!(
            build("open-setting", &[("setting", "nope")])
                .unwrap_err()
                .code(),
            "not-found"
        );
        assert_eq!(
            build("sign-in", &[("agent", "claude")]),
            Ok(Act::SignIn(crate::agent::AgentKind::Claude))
        );
        assert_eq!(
            build("sign-in", &[("agent", "nope")]).unwrap_err().code(),
            "not-found"
        );
    }

    /// A new action without a way in from the command line fails here.
    #[test]
    fn every_action_builds_from_the_command_line() {
        let switch = crate::settings_registry::ALL
            .iter()
            .find(|e| e.switch.is_some())
            .unwrap()
            .key;
        for def in ACTIONS {
            let args: Vec<(&str, &str)> = def
                .args
                .iter()
                .map(|a| {
                    let value = match a.kind {
                        ArgKind::Number { .. } | ArgKind::Line => "1",
                        ArgKind::Env => "arakun",
                        ArgKind::Project => "arakun",
                        ArgKind::Session => "s1",
                        ArgKind::Pull => "o/r#1",
                        ArgKind::Run => "77",
                        ArgKind::View => "runs",
                        ArgKind::Setting => switch,
                        ArgKind::Agent => "claude",
                        ArgKind::Text | ArgKind::Path | ArgKind::Url => "x",
                    };
                    (a.name, value)
                })
                .collect();
            match build(def.name, &args) {
                Ok(act) => assert_eq!(act.name(), def.name),
                Err(r) => panic!("{}: {r}", def.name),
            }
        }
    }

    #[test]
    fn ls_json_lists_tabs_panes_and_sessions_with_their_ids() {
        let mut w = window();
        let shown = &mut w.projects[0].environments[0];
        shown.tabs = vec![
            ListedTab {
                id: 3,
                kind: "session",
                title: "Fix the build".into(),
                focused: true,
            },
            ListedTab {
                id: 5,
                kind: "file",
                title: "main.rs".into(),
                focused: false,
            },
        ];
        shown.panes = vec![
            ListedPane {
                tab: 3,
                focused: true,
            },
            ListedPane {
                tab: 5,
                focused: false,
            },
        ];
        shown.real = Some("/real/arakun".into());
        assert_eq!(
            serde_json::to_value(&w).unwrap(),
            serde_json::json!({"projects": [{
                "name": "arakun",
                "path": CHECKOUT,
                "environments": [
                    {
                        "path": CHECKOUT,
                        "label": "arakun",
                        "branch": "main",
                        "shown": true,
                        "tabs": [
                            {"id": 3, "kind": "session", "title": "Fix the build", "focused": true},
                            {"id": 5, "kind": "file", "title": "main.rs", "focused": false},
                        ],
                        "panes": [{"tab": 3, "focused": true}, {"tab": 5, "focused": false}],
                        "sessions": [{"id": "s1", "status": "idle", "title": "session s1"}],
                    },
                    {
                        "path": WORKTREE,
                        "label": "arakun / keen-coral",
                        "branch": "main",
                        "shown": false,
                        "tabs": [],
                        "panes": [],
                        "sessions": [{"id": "s2", "status": "idle", "title": "session s2"}],
                    },
                ],
            }]})
        );
        assert_eq!(
            serde_json::to_value(Listing::default()).unwrap(),
            serde_json::json!({"projects": []})
        );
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

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("arakun-nested-git-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn nested_git_repo_is_not_matched_to_the_ancestor() {
        let home = scratch("dir");
        let repo = home.join("code/repo");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::create_dir_all(repo.join("src")).unwrap();
        assert!(has_nested_git(&repo, &home));
        assert!(has_nested_git(&repo.join("src"), &home));
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn a_worktree_of_the_ancestors_own_repo_is_the_same_project() {
        let project = scratch("own-wt");
        std::fs::create_dir_all(project.join(".git/worktrees/agent-a")).unwrap();
        let wt = project.join(".claude/worktrees/agent-a");
        std::fs::create_dir_all(wt.join("src")).unwrap();
        let gitdir = project.join(".git/worktrees/agent-a");
        std::fs::write(wt.join(".git"), format!("gitdir: {}\n", gitdir.display())).unwrap();
        assert!(!has_nested_git(&wt.join("src"), &project));
        std::fs::remove_dir_all(&project).unwrap();
    }

    #[test]
    fn worktree_git_file_counts_as_a_repo() {
        let home = scratch("file");
        let wt = home.join("wt");
        std::fs::create_dir_all(&wt).unwrap();
        std::fs::write(wt.join(".git"), "gitdir: /elsewhere").unwrap();
        assert!(has_nested_git(&wt, &home));
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn plain_subfolders_and_the_root_itself_still_match() {
        let home = scratch("plain");
        // The environment's own repo is not nested in itself.
        std::fs::create_dir_all(home.join(".git")).unwrap();
        std::fs::create_dir_all(home.join("a/b")).unwrap();
        assert!(!has_nested_git(&home.join("a/b"), &home));
        assert!(!has_nested_git(&home, &home));
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn json_shape_of_ls() {
        use super::tab_kind;
        use crate::agent::AgentKind;
        use crate::model::{Status, TabKind};
        let kinds = [
            TabKind::NewSession,
            TabKind::Session {
                agent: AgentKind::Claude,
                id: "1a2b".into(),
            },
            TabKind::Browser {
                url: "https://arakun.dev".into(),
            },
            TabKind::File {
                path: "/p/a.rs".into(),
            },
            TabKind::EntryDiff { n: 1 },
            TabKind::Notes,
        ];
        let tab = |kind: &TabKind| ListedTab {
            id: 1,
            kind: tab_kind(kind),
            title: "a tab".into(),
            focused: true,
        };
        let statuses = [
            Status::Idle,
            Status::Working,
            Status::NeedsInput,
            Status::Error,
        ];
        let session = |status| ListedSession {
            id: "1a2b".into(),
            status: crate::phone::wire::status(status),
            title: "Fix it".into(),
        };
        let env = ListedEnv {
            tabs: kinds.iter().map(tab).collect(),
            panes: vec![ListedPane {
                tab: 1,
                focused: true,
            }],
            sessions: statuses.into_iter().map(session).collect(),
            ..env("/p", "p/main", true, &[])
        };
        let listing = Listing {
            projects: vec![ListedProject {
                name: "p".into(),
                path: "/p".into(),
                environments: vec![env],
                runs: Vec::new(),
            }],
        };
        let listing = serde_json::to_value(listing).unwrap();
        crate::json_shape::Shape::new("arakun ls --json", [listing])
            .words(&[
                "projects[].environments[].sessions[].status",
                "projects[].environments[].tabs[].kind",
            ])
            .check();
    }
}
