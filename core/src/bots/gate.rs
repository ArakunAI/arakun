//! The gate between a bot's sessions and what leaves this computer. A bot's
//! chats and the workers it starts run with two things in their environment:
//!
//! - Git sends every push to a remote helper, `git-remote-arakun-held`, by a
//!   `pushInsteadOf` rule. Fetches are not touched, and neither is a push to
//!   a repository on this computer.
//! - A `gh` in front of the real one on `PATH`.
//!
//! Claude Code also asks `arakun-held-tool` before each call of an MCP tool, by
//! the hook `service.rs` lays over the session's settings.
//!
//! All are this binary under another name. It reads what the person lets
//! the bot do (`autonomy.rs`) and lets it through, holds it as a question in
//! the bot's queue (`held.rs`), or refuses it. That works for every agent
//! that runs as a process, on every system.
//!
//! It keeps an agent that does its work the usual way to the person's choice.
//! It is no sandbox: a program written to get around it, with the person's
//! own rights on their computer, can.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::{BufRead, Read as _, Write};
use std::path::{Path, PathBuf};

use super::autonomy::{Act, Level};
use super::gh::{self, Does};
use super::held::{self, Held, Program, Ref, Todo, What};
use super::record::Bot;
use super::service::{self, Verdict};
use super::store;

/// Set to the bot's id in its chats and its workers.
pub const HELD_VAR: &str = "ARAKUN_HELD_BOT";
const HELPER: &str = "git-remote-arakun-held";
/// What Claude Code asks before each call of a service's tool.
const TOOL: &str = "arakun-held-tool";
/// Turns off the claude.ai connectors in any Claude Code under a session, one
/// the bot starts from a shell too.
pub const NO_CONNECTORS_VAR: &str = "ENABLE_CLAUDEAI_MCP_SERVERS";
const SCHEME: &str = "arakun-held::";

/// The bot this process works for, when it is held.
pub fn held_bot() -> Option<String> {
    std::env::var(HELD_VAR).ok().filter(|s| !s.is_empty())
}

/// The folder with the names the gate goes by: beside the `arakun` shim, but
/// only on the `PATH` of sessions that are held.
fn dir() -> Option<PathBuf> {
    Some((crate::host::get().shim_dir)()?.parent()?.join("held"))
}

/// Puts the `arakun` in `shims` under the gate's names in `dir`.
fn link(shims: &Path, dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let ext = std::env::consts::EXE_SUFFIX;
    let arakun = shims.join(format!("arakun{ext}"));
    for name in ["gh", HELPER, TOOL] {
        let to = dir.join(format!("{name}{ext}"));
        #[cfg(unix)]
        {
            if std::fs::read_link(&to).is_ok_and(|t| t == arakun) {
                continue;
            }
            let _ = std::fs::remove_file(&to);
            std::os::unix::fs::symlink(&arakun, &to)?;
        }
        #[cfg(windows)]
        {
            let same = |a: &Path, b: &Path| {
                let (a, b) = (std::fs::metadata(a).ok()?, std::fs::metadata(b).ok()?);
                Some(a.len() == b.len() && a.modified().ok()? == b.modified().ok()?)
            };
            // One still running from before an update cannot be replaced, and
            // holds just the same.
            if same(&arakun, &to) == Some(true)
                || (std::fs::remove_file(&to).is_err() && to.exists())
            {
                continue;
            }
            std::fs::hard_link(&arakun, &to)
                .or_else(|_| std::fs::copy(&arakun, &to).map(|_| ()))?;
        }
    }
    Ok(())
}

/// What a session of `bot`, or of its worker, gets in its environment over
/// `path`; `dirs` are the folders it works in. An error means it cannot be
/// held, so it must not start. Blocking.
pub fn env(bot: &str, dirs: &[PathBuf], path: OsString) -> Result<Vec<(String, OsString)>, String> {
    let shims = (crate::host::get().shim_dir)();
    let (Some(shims), Some(dir)) = (shims, dir()) else {
        return Err("Arakun has no command of its own on this computer to hold pushes with".into());
    };
    link(&shims, &dir).map_err(|e| format!("could not set up {}: {e}", dir.display()))?;
    let path = std::env::join_paths(std::iter::once(dir).chain(std::env::split_paths(&path)))
        .map_err(|e| e.to_string())?;
    let mut env = vec![
        ("PATH".into(), path),
        ("GIT_CONFIG_PARAMETERS".into(), git_rules(dirs)?.into()),
        (HELD_VAR.into(), bot.into()),
    ];
    let root = store::root();
    let known = store::services(&root).load();
    if !store::find(&root, bot).is_some_and(|b| service::any_of_account(&b, &known)) {
        env.push((NO_CONNECTORS_VAR.into(), "false".into()));
    }
    Ok(env)
}

/// The program Claude Code asks before each call of a service's tool; there
/// once [`env`] worked.
pub fn tool_hook() -> Option<PathBuf> {
    Some(dir()?.join(format!("{TOOL}{}", std::env::consts::EXE_SUFFIX)))
}

/// The rules that send every push to the helper, as `git -c` hands settings
/// to what it starts. The empty prefix matches every address, but an address
/// rule of the person's own is longer and would win, and one of a remote's
/// `pushurl` is not looked up at all: each remote of `dirs` that has one gets
/// a rule for its whole address.
fn git_rules(dirs: &[PathBuf]) -> Result<String, String> {
    let mut rules = vec![(format!("url.{SCHEME}.pushInsteadOf"), String::new())];
    for dir in dirs {
        own_rules(dir, &mut rules)?;
    }
    let quote = |s: &str| format!("'{}'", s.replace('\'', "'\\''").replace('!', "'\\!'"));
    Ok(rules
        .iter()
        .map(|(k, v)| format!("{}={}", quote(k), quote(v)))
        .collect::<Vec<_>>()
        .join(" "))
}

fn own_rules(cwd: &Path, rules: &mut Vec<(String, String)>) -> Result<(), String> {
    let git = |args: &[&str]| -> Option<String> {
        let mut cmd = crate::platform::command("git");
        cmd.arg("-C").arg(cwd).args(args);
        cmd.env_remove("GIT_CONFIG_PARAMETERS");
        let out =
            crate::platform::output_within(&mut cmd, None, std::time::Duration::from_secs(20))
                .ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
    };
    let own = r"^(url\..*\.pushinsteadof|remote\..*\.pushurl)$";
    if git(&["config", "--get-regexp", own]).is_some_and(|s| !s.is_empty()) {
        for remote in git(&["remote"]).unwrap_or_default().lines() {
            let explicit = git(&["config", "--get-all", &format!("remote.{remote}.pushurl")]);
            if let Some(urls) = explicit.filter(|u| !u.is_empty()) {
                let fetch = git(&["config", "--get", &format!("remote.{remote}.url")]);
                for url in urls.lines() {
                    if fetch.as_deref() == Some(url) {
                        return Err(format!(
                            "the remote {remote} has a pushurl equal to its url, so Arakun can't hold its pushes; remove it with: git config --unset-all remote.{remote}.pushurl"
                        ));
                    }
                    rules.push((format!("url.{SCHEME}{url}.insteadOf"), url.to_string()));
                }
                continue;
            }
            let (Some(raw), Some(to)) = (
                git(&["config", "--get", &format!("remote.{remote}.url")]),
                git(&["remote", "get-url", "--push", remote]),
            ) else {
                continue;
            };
            rules.push((format!("url.{SCHEME}{to}.pushInsteadOf"), raw));
        }
    }
    Ok(())
}

/// Runs the gate when this process was started under one of its names.
pub fn main() -> Option<i32> {
    let stem = |p: &Path| Some(p.file_stem()?.to_str()?.to_lowercase());
    let typed = std::env::args_os().next().map(PathBuf::from);
    let exe = std::env::current_exe().ok();
    let names = [typed, exe].map(|p| p.as_deref().and_then(stem));
    let is = |name: &str| names.iter().flatten().any(|n| n == name);
    let args: Vec<String> = std::env::args().skip(1).collect();
    if is(HELPER) {
        let url = args.get(1).cloned().unwrap_or_default();
        let remote = args.first().cloned().unwrap_or_default();
        let git_dir = std::env::var_os("GIT_DIR").map_or_else(|| ".git".into(), PathBuf::from);
        let done = helper(
            &Gate::here(),
            &git_dir,
            &remote,
            &url,
            std::io::stdin().lock(),
            std::io::stdout().lock(),
        );
        return Some(match done {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("arakun: {e}");
                1
            }
        });
    }
    if is(TOOL) {
        let mut gate = Gate::here();
        gate.bot = args.first().cloned().or(gate.bot);
        let mut input = String::new();
        let said = match std::io::stdin().read_to_string(&mut input) {
            Ok(_) => gate.tool(&input),
            Err(e) => Err(format!(
                "Arakun stopped this: it could not read the call: {e}"
            )),
        };
        let Some(out) = tool_answer(said) else {
            return Some(0);
        };
        // One it can't tell Claude Code must not pass for a yes: 2 blocks.
        let told = writeln!(std::io::stdout(), "{out}");
        return Some(if told.is_ok() { 0 } else { 2 });
    }
    is("gh").then(|| run_gh(&args))
}

/// The hook's answer: None leaves the call to go on as in any session.
fn tool_answer(said: Result<bool, String>) -> Option<serde_json::Value> {
    let mut out = serde_json::json!({
        "hookEventName": "PreToolUse",
        // The person let it when they connected the service: no second
        // question in the chat.
        "permissionDecision": "allow",
    });
    match said {
        Ok(false) => return None,
        Ok(true) => {}
        Err(why) => {
            out["permissionDecision"] = "deny".into();
            out["permissionDecisionReason"] = why.into();
        }
    }
    Some(serde_json::json!({ "hookSpecificOutput": out }))
}

/// Whose session this process works for.
struct Gate {
    root: PathBuf,
    bot: Option<String>,
    session: Option<String>,
    /// Whether an address is on this computer, so a push there leaves
    /// nothing; tests have no other kind to push to.
    is_here: fn(&str) -> bool,
}

impl Gate {
    fn here() -> Gate {
        Gate {
            root: store::root(),
            bot: held_bot(),
            session: std::env::var(crate::agent::SESSION_VAR)
                .ok()
                .filter(|s| !s.is_empty()),
            is_here,
        }
    }

    /// Whether something that is all of `acts` goes on; else what the agent
    /// is told: it was refused, or `held` waits as a question in the queue.
    /// The bot is read again each time, since the person may have changed
    /// what it may do.
    fn judge(&self, acts: &[Act], held: impl FnOnce() -> Held) -> Result<(), String> {
        let bot = self.bot()?;
        match bot.autonomy.allows(acts) {
            Level::Alone => Ok(()),
            Level::Never => Err(refused(&bot, acts)),
            Level::Ask => Err(self.hold(&bot, held())),
        }
    }

    fn bot(&self) -> Result<Bot, String> {
        let id = self
            .bot
            .as_deref()
            .ok_or("Arakun stopped this: it does not know which bot this session is of")?;
        store::list(&self.root)
            .into_iter()
            .find(|b| b.id == id)
            .ok_or_else(|| format!("Arakun stopped this: the bot {id} is gone"))
    }

    /// Whether the call of a service's tool in `input`, as Claude Code writes
    /// it to its hooks, goes on, and whether the person let it when they
    /// connected the service; else what the agent is told.
    fn tool(&self, input: &str) -> Result<bool, String> {
        let bot = self.bot()?;
        let call = serde_json::from_str(input)
            .ok()
            .and_then(|v| service::Call::read(&v))
            .ok_or("Arakun stopped this: it could not read the call")?;
        let known = store::services(&self.root).load();
        match service::judge(&bot, &known, &call) {
            Verdict::Own => Ok(false),
            Verdict::Go => Ok(true),
            Verdict::Ask => Err(self.hold(&bot, call.held(&known)?)),
            Verdict::Refuse(why) => Err(why),
        }
    }

    /// Whether a call of one of Arakun's own services goes on; else what the
    /// agent is told.
    fn own_service(&self, call: &service::Call) -> Result<(), String> {
        let bot = self.bot()?;
        let known = store::services(&self.root).load();
        match service::judge(&bot, &known, call) {
            Verdict::Own | Verdict::Go => Ok(()),
            Verdict::Ask => Err(self.hold(&bot, call.held(&known)?)),
            Verdict::Refuse(why) => Err(why),
        }
    }

    /// Whether `arakun <args>`, a command of `arakun linear`, goes on; else
    /// what the agent is told. `input` reads the standard input, for a comment
    /// that comes from there.
    fn linear(&self, args: &[String], input: impl FnOnce() -> String) -> Result<(), String> {
        let bot = self.bot()?;
        let reads = matches!(args[1].as_str(), "show" | "list" | "help");
        match service::judge_linear(&bot, !reads) {
            Verdict::Own | Verdict::Go => Ok(()),
            Verdict::Refuse(why) => Err(why),
            Verdict::Ask => {
                let stdin = matches!(args, [_, _, _, text] if text == "-").then(input);
                let (what, words) = match args {
                    [_, verb, on, text @ ..] if verb == "comment" => (
                        What::Comment { on: on.clone() },
                        stdin.clone().unwrap_or_else(|| text.join(" ")),
                    ),
                    _ => (
                        What::Command {
                            line: held::line("arakun", args),
                        },
                        String::new(),
                    ),
                };
                let todo = Todo::Run {
                    program: Program::Arakun,
                    args: args.to_vec(),
                    cwd: std::env::current_dir().unwrap_or_default(),
                    stdin,
                };
                let held = Held::new(vec![Act::Comment], what, todo);
                Err(self.hold(&bot, held.with_detail(&words)))
            }
        }
    }

    fn hold(&self, bot: &Bot, mut held: Held) -> String {
        held.session.clone_from(&self.session);
        // What a member does for its group is asked for by who leads it.
        let groups = store::groups(&self.root).load();
        let task = self.session.as_deref().and_then(|s| groups.task_of(s));
        let leader = task.and_then(|(g, _)| store::find(&self.root, &g.leader));
        if leader.is_some() {
            held.member = Some(bot.name.clone());
        }
        let asks = leader.as_ref().unwrap_or(bot);
        let text = held.text();
        let done = store::items(&self.root, &asks.id).edit(|items| {
            let n = items.hold(held, crate::model::unix_now());
            (true, n)
        });
        match done {
            Ok(_) if leader.is_some() => format!(
                "Arakun held this: {} asks the person first, in the tasks of {name}, who leads your group: {text}\nWhen they say yes, Arakun does exactly this and tells {name}. Don't run it again and don't look for another way: finish what else there is, and say in your last message that this waits.",
                bot.name,
                name = asks.name
            ),
            Ok(n) => format!(
                "Arakun held this: {name} asks the person first. It is #{n} in {name}'s tasks: {text}\nWhen they say yes, Arakun does exactly this and tells {name}'s Home Chat how it went. Leave #{n} as it is until then. Don't run it again and don't look for another way: finish what else there is, or end your turn.",
                name = bot.name
            ),
            Err(e) => format!("Arakun held this, and could not ask the person: {e}"),
        }
    }
}

/// The tools of Arakun's own services that `bot` may use now, as its agent is
/// told of them.
pub fn tools_for(root: &Path, bot: &str) -> Vec<serde_json::Value> {
    let Some(bot) = store::find(root, bot) else {
        return Vec::new();
    };
    let own = |c: &&service::Connection| c.service.starts_with(service::OWN_PREFIX);
    let all = bot.connections.iter().filter(own);
    all.flat_map(|c| {
        let reads = c.access == service::Access::Read || bot.autonomy.comment == Level::Never;
        super::remote::told(root, &c.service, reads)
    })
    .collect()
}

/// Makes the call of `name`, a tool of [`tools_for`], that a session of `bot`
/// asks for, or holds it as a question for the person: what the service
/// answered, or what the agent is told. Blocking, minutes.
pub fn call_for(
    root: &Path,
    bot: &str,
    session: Option<&str>,
    name: &str,
    args: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    let (service, tool) = super::remote::named(root, name).ok_or_else(|| {
        format!("Arakun stopped this: no service connected to you has a tool {name}")
    })?;
    let gate = Gate {
        root: root.to_path_buf(),
        bot: Some(bot.to_string()),
        session: session.map(String::from),
        is_here,
    };
    let signed_in = super::remote::signed_in(root, &service);
    gate.own_service(&service::Call::own(
        &service,
        signed_in,
        &tool,
        args.clone(),
    ))?;
    super::remote::call(root, &service, signed_in, &tool, args)
}

/// What a session of `bot` is told about something of `acts` it may never do.
pub fn refused(bot: &Bot, acts: &[Act]) -> String {
    let act = acts
        .iter()
        .find(|a| bot.autonomy.get(**a) == Level::Never)
        .copied()
        .unwrap_or(Act::Merge);
    format!(
        "Arakun stopped this: the person set {} to never {}. Don't look for another way; tell them what you would have done.",
        bot.name,
        act.says()
    )
}

// ---- gh ----

/// The flags whose value is a file of words to post, and the same flag's form
/// for the standard input.
const BODY_FILES: [(&str, &str); 2] = [("-F", "--body-file"), ("--input", "--input")];

/// Reads the files a command posts from, so what is held is what the agent
/// wrote now and not what the file says later: the new arguments, and the
/// standard input to give them.
fn pin(
    args: &[String],
    mut stdin: Option<String>,
    read: &dyn Fn(&str) -> Option<String>,
) -> (Vec<String>, Option<String>) {
    let api = args.first().is_some_and(|a| a == "api");
    let mut out = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        // `-F` is a field of `gh api` and a file everywhere else.
        if api && (a == "-F" || a == "--field") {
            let v = it.next().cloned().unwrap_or_default();
            match v.split_once("=@").and_then(|(k, f)| Some((k, read(f)?))) {
                Some((k, text)) => out.extend(["-f".to_string(), format!("{k}={text}")]),
                None => out.extend([a.clone(), v]),
            }
            continue;
        }
        let long = BODY_FILES
            .iter()
            .find(|(s, l)| (a == s && !(api && *s == "-F")) || a == l);
        let joined = BODY_FILES
            .iter()
            .find_map(|(_, l)| Some((*l, a.strip_prefix(l)?.strip_prefix('=')?.to_string())));
        let (flag, file) = match (long, joined) {
            (Some((_, l)), _) => (*l, it.next().cloned().unwrap_or_default()),
            (None, Some((l, f))) => (l, f),
            (None, None) => {
                out.push(a.clone());
                continue;
            }
        };
        match read(&file).filter(|_| file != "-") {
            Some(text) => {
                stdin = Some(text);
                out.extend([flag.to_string(), "-".to_string()]);
            }
            // Not a file, as `-F` in `gh workflow run`: as it was typed.
            None if long.is_some() => out.extend([a.clone(), file]),
            None => out.push(a.clone()),
        }
    }
    (out, stdin)
}

/// Whether a command reads its standard input, which must not be waited for
/// otherwise: an agent's shell may leave it open.
fn reads_stdin(args: &[String]) -> bool {
    args.iter()
        .any(|a| a == "-" || a.ends_with("=-") || a.ends_with("=@-"))
}

fn run_gh(args: &[String]) -> i32 {
    let mut stdin = None;
    if reads_stdin(args) {
        let mut text = String::new();
        if let Err(e) = std::io::stdin().read_to_string(&mut text) {
            eprintln!("arakun: could not read the standard input: {e}");
            return 1;
        }
        stdin = Some(text);
    }
    let typed = stdin.clone();
    let read = move |f: &str| match f {
        "-" => typed.clone(),
        f => std::fs::read_to_string(f).ok(),
    };
    match judge_gh(&Gate::here(), args, stdin.clone(), &read) {
        Ok(()) => real_gh(args, stdin.as_deref()),
        Err(why) => {
            eprintln!("{why}");
            1
        }
    }
}

/// Whether `gh <args>` goes on, or what the agent is told instead.
fn judge_gh(
    gate: &Gate,
    args: &[String],
    stdin: Option<String>,
    read: &dyn Fn(&str) -> Option<String>,
) -> Result<(), String> {
    let (acts, what) = match gh::does(args, read) {
        Does::Reads => return Ok(()),
        Does::ShowsToken => {
            return Err(
                "Arakun does not show the person's GitHub token to a bot. `gh` works without it."
                    .into(),
            );
        }
        Does::Acts(acts, what) => (acts, what),
    };
    gate.judge(&acts.clone(), || {
        let (pinned, stdin) = pin(args, stdin, read);
        let words = gh::flag(args, "-b", "--body")
            .filter(|_| args.first().is_some_and(|a| a != "api"))
            .map(String::from)
            .or_else(|| stdin.clone())
            .or_else(|| {
                pinned
                    .iter()
                    .find_map(|a| a.strip_prefix("body=").map(String::from))
            })
            .unwrap_or_default();
        Held::new(
            acts,
            what,
            Todo::Run {
                program: Program::Gh,
                args: pinned,
                cwd: std::env::current_dir().unwrap_or_default(),
                stdin,
            },
        )
        .with_detail(&words)
    })
}

/// The `gh` behind this one, with the agent's own input and output.
fn real_gh(args: &[String], stdin: Option<&str>) -> i32 {
    let own = dir();
    let path = std::env::var_os("PATH").unwrap_or_default();
    let dirs = std::env::split_paths(&path).filter(|d| Some(d) != own.as_ref());
    let Some(gh) = crate::platform::find_in(dirs, "gh") else {
        eprintln!("gh: command not found");
        return 127;
    };
    let mut cmd = crate::platform::command(gh);
    cmd.args(args);
    if stdin.is_some() {
        cmd.stdin(std::process::Stdio::piped());
    }
    let done = cmd.spawn().and_then(|mut child| {
        if let (Some(text), Some(mut pipe)) = (stdin, child.stdin.take()) {
            // It may end without reading it all.
            let _ = pipe.write_all(text.as_bytes());
        }
        child.wait()
    });
    match done {
        Ok(status) => status.code().unwrap_or(1),
        Err(e) => {
            eprintln!("arakun: could not start gh: {e}");
            1
        }
    }
}

/// What a held session's `arakun` hands the window, which starts terminals
/// and sessions in the session's name: the variables that hold it.
pub fn carried() -> Vec<(String, String)> {
    if held_bot().is_none() {
        return Vec::new();
    }
    [
        "PATH",
        "GIT_CONFIG_PARAMETERS",
        HELD_VAR,
        crate::agent::SESSION_VAR,
    ]
    .into_iter()
    .filter_map(|k| Some((k.to_string(), std::env::var(k).ok()?)))
    .collect()
}

/// The bot in what [`carried`] gave.
pub fn carried_bot(held: &[(String, String)]) -> Option<&str> {
    let (_, bot) = held.iter().find(|(k, _)| k == HELD_VAR)?;
    Some(bot)
}

/// Window actions that start work outside the bot's sessions, where nothing
/// holds it.
const NOT_FOR_BOTS: [&str; 6] = [
    "run-in-terminal",
    "ask",
    "send",
    "send-now",
    "fix-run",
    "review-pull",
];

/// Refuses, in a held session, what would start an agent the gate does not
/// reach: one outside the window. None lets it go on.
pub fn only_in_window() -> Option<i32> {
    held_bot()?;
    eprintln!(
        "Arakun stopped this: a bot's worker runs in the window, where Arakun holds it to what the bot may do. Use `arakun agent start` without --headless or --server."
    );
    Some(1)
}

/// The `arakun` commands a held session may not run as they are: Linear goes
/// by the bot's connection to it, and what starts work nothing holds is
/// refused. None lets it go on.
pub fn judge_arakun(args: &[String]) -> Option<i32> {
    held_bot()?;
    if let [first, run, name, ..] = args
        && first == "action"
        && run == "run"
        && NOT_FOR_BOTS.contains(&name.as_str())
    {
        eprintln!(
            "Arakun stopped this: a bot can't use the action {name}. Do it in this session, or start a worker with `arakun agent start`."
        );
        return Some(1);
    }
    if args.first().is_none_or(|a| a != "linear")
        || args.len() < 2
        || args.iter().any(|a| a == "--help" || a == "-h")
    {
        return None;
    }
    let input = || {
        let mut text = String::new();
        let read = std::io::stdin().read_to_string(&mut text);
        read.map(|_| text).unwrap_or_default()
    };
    let why = Gate::here().linear(args, input).err()?;
    eprintln!("{why}");
    Some(1)
}

// ---- git push ----

/// Whether `url` is a repository on this computer: nothing leaves it.
fn is_here(url: &str) -> bool {
    let drive = url.as_bytes().get(1) == Some(&b':') && url.as_bytes()[0].is_ascii_alphabetic();
    let share = url.starts_with("\\\\") || url.starts_with("//");
    !share && (url.starts_with("file:///") || url.starts_with(['/', '.']) || drive)
}

/// What the remote has: its refs, and its default branch.
fn read_remote(git_dir: &Path, url: &str) -> Result<(BTreeMap<String, String>, String), String> {
    let out = crate::platform::output_within(
        held::git(git_dir).args(["ls-remote", "--symref", url]),
        None,
        std::time::Duration::from_secs(60),
    )
    .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    let (mut refs, mut default) = (BTreeMap::new(), None);
    for l in String::from_utf8_lossy(&out.stdout).lines() {
        let Some((what, name)) = l.split_once('\t') else {
            continue;
        };
        match what.strip_prefix("ref: ") {
            Some(to) if name == "HEAD" => {
                default = to.strip_prefix("refs/heads/").map(String::from);
            }
            Some(_) => {}
            None if name != "HEAD" && !name.ends_with("^{}") => {
                refs.insert(name.to_string(), what.to_string());
            }
            None => {}
        }
    }
    // One that says nothing: the names a default branch has.
    let default = default.unwrap_or_else(|| {
        match refs.contains_key("refs/heads/master") && !refs.contains_key("refs/heads/main") {
            true => "master".into(),
            false => "main".into(),
        }
    });
    Ok((refs, default))
}

/// Git's remote helper protocol (`gitremote-helpers(7)`), as far as a push
/// goes.
fn helper(
    gate: &Gate,
    git_dir: &Path,
    remote: &str,
    url: &str,
    input: impl BufRead,
    mut out: impl Write,
) -> Result<(), String> {
    let io = |e: std::io::Error| e.to_string();
    let shared = held::git_says(
        git_dir,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    );
    let shared = shared.map_or_else(|| git_dir.to_path_buf(), PathBuf::from);
    let (mut refs, mut default) = (BTreeMap::new(), String::new());
    let (mut atomic, mut dry) = (false, false);
    let mut batch: Vec<(String, String, bool)> = Vec::new();
    for l in input.lines() {
        let l = l.map_err(io)?;
        if let Some(spec) = l.strip_prefix("push ") {
            let (force, spec) = match spec.strip_prefix('+') {
                Some(s) => (true, s),
                None => (false, spec),
            };
            let (from, to) = spec.split_once(':').ok_or("git asked for an odd push")?;
            batch.push((from.into(), to.into(), force));
            continue;
        }
        match l.as_str() {
            "capabilities" => write!(out, "option\npush\n\n").map_err(io)?,
            "list" | "list for-push" => {
                (refs, default) = read_remote(&shared, url)?;
                for (name, sha) in &refs {
                    writeln!(out, "{sha} {name}").map_err(io)?;
                }
                writeln!(out).map_err(io)?;
            }
            "" if batch.is_empty() => return Ok(()),
            "" => {
                let mut list = Vec::new();
                for (from, to, force) in batch.drain(..) {
                    let from = match from.as_str() {
                        "" => None,
                        f => Some(
                            held::git_says(git_dir, &["rev-parse", "--verify", f])
                                .ok_or_else(|| format!("{f} is not in this repository"))?,
                        ),
                    };
                    let old = refs.get(&to).cloned();
                    list.push(Ref {
                        from,
                        to,
                        old,
                        force,
                    });
                }
                if dry {
                    for r in &list {
                        writeln!(out, "ok {}", r.to).map_err(io)?;
                    }
                } else {
                    let p = Pushed {
                        gate,
                        git_dir: &shared,
                        remote,
                        url,
                        default: &default,
                        has: &refs,
                        atomic,
                    };
                    p.go(list, &mut out).map_err(io)?;
                }
                writeln!(out).map_err(io)?;
            }
            l => {
                let known = match l.strip_prefix("option ").and_then(|o| o.split_once(' ')) {
                    Some(("atomic", v)) => {
                        atomic = v == "true";
                        true
                    }
                    Some(("dry-run", v)) => {
                        dry = v == "true";
                        true
                    }
                    // What replaces is always pushed against what was read.
                    Some(("verbosity" | "progress" | "cas", _)) => true,
                    Some(_) => false,
                    None => return Err(format!("git asked for {l}, which a push does not need")),
                };
                writeln!(out, "{}", if known { "ok" } else { "unsupported" }).map_err(io)?;
            }
        }
        out.flush().map_err(io)?;
    }
    Ok(())
}

struct Pushed<'a> {
    gate: &'a Gate,
    git_dir: &'a Path,
    remote: &'a str,
    url: &'a str,
    default: &'a str,
    /// The refs GitHub has.
    has: &'a BTreeMap<String, String>,
    atomic: bool,
}

impl Pushed<'_> {
    /// Pushes `refs`, or holds or refuses them, and answers git for each.
    fn go(&self, refs: Vec<Ref>, out: &mut impl Write) -> std::io::Result<()> {
        if !(self.gate.is_here)(self.url) {
            let (acts, what, detail) = held::describe_push(self.git_dir, &refs, self.default);
            let held = || {
                let todo = Todo::Push {
                    git_dir: self.git_dir.to_path_buf(),
                    remote: self.remote.to_string(),
                    url: self.url.to_string(),
                    refs: refs.clone(),
                    atomic: self.atomic,
                };
                let mut held = Held::new(acts.clone(), what, todo).with_detail(&detail);
                held.pulls = held::pulls_of(self.url, &refs, self.has);
                held
            };
            if let Err(why) = self.gate.judge(&acts, held) {
                eprintln!("{why}");
                for r in &refs {
                    writeln!(out, "error {} stopped by Arakun, see above", r.to)?;
                }
                return Ok(());
            }
        }
        let done = held::push(self.git_dir, self.url, &refs, self.atomic)?;
        eprint!("{}", String::from_utf8_lossy(&done.stderr));
        let said = String::from_utf8_lossy(&done.stdout);
        for r in &refs {
            // `<flag>\t<from>:<to>\t<summary>`; `!` is a ref that failed.
            let line = said.lines().find_map(|l| {
                let mut parts = l.splitn(3, '\t');
                let (flag, spec) = (parts.next()?, parts.next()?);
                spec.ends_with(&format!(":{}", r.to))
                    .then(|| (flag, parts.next().unwrap_or_default()))
            });
            match line {
                Some((flag, _)) if flag != "!" => writeln!(out, "ok {}", r.to)?,
                Some((_, why)) => writeln!(out, "error {} {why}", r.to)?,
                None => writeln!(out, "error {} the push failed", r.to)?,
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::item::{LinkKind, Status};
    use super::*;
    use crate::bots::Autonomy;

    /// A bot, a repository with one commit pushed and one not, and the bare
    /// one it pushes to.
    struct Set {
        _tmp: PathBuf,
        gate: Gate,
        work: PathBuf,
        url: String,
    }

    fn git(dir: &Path, args: &[&str]) -> String {
        let mut cmd = crate::platform::command("git");
        for v in [
            "GIT_DIR",
            "GIT_INDEX_FILE",
            "GIT_WORK_TREE",
            "GIT_CONFIG_PARAMETERS",
        ] {
            cmd.env_remove(v);
        }
        cmd.arg("-C").arg(dir);
        cmd.args(["-c", "user.name=t", "-c", "user.email=t@t"]);
        let out = cmd.args(args).output().unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    fn set(name: &str, autonomy: &str) -> Set {
        let t = crate::stored::tests::scratch(&format!("bots-gate-{name}"));
        let (root, bare, work) = (t.join("bots"), t.join("r.git"), t.join("w"));
        std::fs::create_dir_all(&root).unwrap();
        let bot = store::create(&root, "Pip", "", 1).unwrap();
        store::change(&root, &bot.id, |b| {
            b.autonomy = Autonomy::default().parse(autonomy).unwrap();
        })
        .unwrap();
        let name = |p: &Path| p.display().to_string().replace('\\', "/");
        git(&t, &["init", "-q", "--bare", "-b", "main", &name(&bare)]);
        git(&t, &["init", "-q", "-b", "main", &name(&work)]);
        git(&work, &["remote", "add", "origin", &name(&bare)]);
        git(&work, &["commit", "-q", "--allow-empty", "-m", "one"]);
        git(&work, &["push", "-q", "origin", "main"]);
        git(&work, &["checkout", "-q", "-b", "fix"]);
        std::fs::write(work.join("a.txt"), "a\n").unwrap();
        git(&work, &["add", "."]);
        git(&work, &["commit", "-q", "-m", "two"]);
        Set {
            gate: Gate {
                root,
                bot: Some("pip".into()),
                session: Some("s1".into()),
                is_here: |_| false,
            },
            url: name(&bare),
            work,
            _tmp: t,
        }
    }

    impl Set {
        fn push(&self, spec: &str) -> String {
            let input = format!("capabilities\noption cas x:y\nlist for-push\n{spec}\n\n\n");
            let mut out = Vec::new();
            helper(
                &self.gate,
                &self.work.join(".git"),
                "origin",
                &self.url,
                input.as_bytes(),
                &mut out,
            )
            .unwrap();
            String::from_utf8(out).unwrap()
        }

        fn there(&self) -> String {
            git(
                Path::new(&self.url),
                &["for-each-ref", "--format=%(refname:short) %(subject)"],
            )
        }

        fn items(&self) -> super::super::Items {
            store::items(&self.gate.root, "pip").load()
        }

        fn gh(&self, args: &[&str]) -> Result<(), String> {
            let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
            judge_gh(&self.gate, &args, None, &|f| {
                std::fs::read_to_string(f).ok()
            })
        }
    }

    #[test]
    fn a_push_waits_for_a_yes_and_then_happens_as_it_was() {
        let s = set("waits", "ask");
        let out = s.push("push refs/heads/fix:refs/heads/fix");
        assert!(out.contains("error refs/heads/fix"), "{out}");
        assert_eq!(s.there(), "main one");
        let items = s.items();
        let item = &items.items[0];
        assert_eq!(item.status, Status::WaitingOnYou);
        assert_eq!(item.links[0].kind, LinkKind::Session);
        let held = item.question.as_ref().unwrap().held.clone().unwrap();
        assert_eq!(
            item.question.as_ref().unwrap().shown(),
            "Push the new branch fix?"
        );
        assert!(held.detail.contains("1 file changed"), "{}", held.detail);
        assert!(held.detail.ends_with("two"), "{}", held.detail);
        // The branch goes on after the question: what was asked is pushed.
        git(&s.work, &["commit", "-q", "--allow-empty", "-m", "three"]);
        held.run().unwrap();
        assert_eq!(s.there(), "fix two\nmain one");
        assert_eq!(
            git(&s.work, &["log", "-1", "--format=%s", "origin/fix"]),
            "two"
        );
    }

    /// What Claude Code tells the hook of one call.
    fn call(tool: &str) -> String {
        serde_json::json!({
            "hook_event_name": "PreToolUse",
            "tool_name": format!("mcp__claude_ai_Slack__{tool}"),
            "tool_input": {"to": "Ana", "text": "At 10"},
            "mcp_server": {"name": "claude.ai Slack", "source": "claudeai"},
        })
        .to_string()
    }

    #[test]
    fn a_tool_that_writes_waits_with_its_exact_words() {
        use crate::bots::service::{Access, Account, Connection, Service, Services, State, Tool};
        let s = set("tool", "ask");
        let root = &s.gate.root;
        // Not connected: refused, and nobody is asked.
        let why = s.gate.tool(&call("search")).unwrap_err();
        assert!(why.contains("Slack is not connected to Pip"), "{why}");
        store::change(root, "pip", |b| {
            b.connections = vec![Connection {
                service: "claude.ai Slack".into(),
                access: Access::Ask,
            }];
        })
        .unwrap();
        let tool = |name: &str, reads| Tool {
            name: name.into(),
            reads,
            deletes: false,
        };
        store::services(root)
            .save(&Services {
                services: vec![Service {
                    name: "claude.ai Slack".into(),
                    account: Account::Claude,
                    state: State::Connected,
                    tools: vec![tool("search", true), tool("send", false)],
                    ..Service::default()
                }],
                looked: 1,
            })
            .unwrap();
        assert_eq!(s.gate.tool(&call("search")), Ok(true));
        assert!(s.items().items.is_empty());
        for _ in 0..2 {
            let why = s.gate.tool(&call("send")).unwrap_err();
            assert!(why.contains("Arakun held this"), "{why}");
        }
        let items = s.items();
        assert_eq!(items.items.len(), 1);
        let question = items.items[0].question.as_ref().unwrap();
        assert_eq!(question.shown(), "Use send in Slack?");
        let held = question.held.as_ref().unwrap();
        assert!(held.detail.contains("text: At 10"), "{}", held.detail);
        let Todo::Tool { args, tool, .. } = &held.todo else {
            panic!("{:?}", held.todo);
        };
        assert_eq!(tool, "send");
        assert_eq!(*args, serde_json::json!({"to": "Ana", "text": "At 10"}));
    }

    #[test]
    fn linear_goes_by_its_connection() {
        use crate::bots::service::{Access, Connection, LINEAR};
        let s = set("linear", "own");
        let go = |line: &str| {
            let args: Vec<String> = line.split(' ').map(String::from).collect();
            s.gate.linear(&args, || "From a file".into())
        };
        assert!(
            go("linear show ARK-1")
                .unwrap_err()
                .contains("not connected")
        );
        store::change(&s.gate.root, "pip", |b| {
            b.connections = vec![Connection {
                service: LINEAR.into(),
                access: Access::Ask,
            }];
        })
        .unwrap();
        assert_eq!(go("linear show ARK-1"), Ok(()));
        // Asked even of one that comments on GitHub alone.
        assert!(go("linear comment ARK-1 -").unwrap_err().contains("held"));
        let items = s.items();
        let q = items.items[0].question.as_ref().unwrap();
        assert_eq!(q.shown(), "Post this comment on ARK-1?");
        let held = q.held.as_ref().unwrap();
        assert_eq!(held.detail, "From a file");
        assert!(matches!(&held.todo, Todo::Run { stdin: Some(t), .. } if t == "From a file"));
    }

    #[test]
    fn a_call_the_gate_can_not_read_is_stopped() {
        let s = set("tool-odd", "own");
        for input in ["", "{}", r#"{"tool_name": "mcp__x__y"}"#] {
            assert!(s.gate.tool(input).is_err());
        }
        let deny = tool_answer(Err("no".into())).unwrap();
        assert_eq!(deny["hookSpecificOutput"]["permissionDecision"], "deny");
        let allow = tool_answer(Ok(true)).unwrap();
        assert_eq!(allow["hookSpecificOutput"]["permissionDecision"], "allow");
        assert_eq!(tool_answer(Ok(false)), None);
    }

    #[test]
    fn a_member_asks_in_its_leaders_queue() {
        let s = set("member", "ask");
        let root = &s.gate.root;
        store::create(root, "Ivy", "", 1).unwrap();
        let mut all = super::super::Groups::default();
        all.put(None, "Shop", "ivy", &["pip".into()], &store::list(root), 1)
            .unwrap();
        all.list[0].give("pip", "Fix it", None, None, 2).unwrap();
        all.list[0].sent(1, "s1", 3);
        store::groups(root).save(&all).unwrap();
        let out = s.push("push refs/heads/fix:refs/heads/fix");
        assert!(out.contains("error refs/heads/fix"), "{out}");
        assert!(s.items().items.is_empty());
        let ivys = store::items(root, "ivy").load();
        let asks = ivys.items[0].question.as_ref().unwrap().shown();
        assert_eq!(asks, "Pip asks: Push the new branch fix?");
    }

    #[test]
    fn pushing_again_changes_the_question_there_is() {
        let s = set("again", "ask");
        s.push("push refs/heads/fix:refs/heads/fix");
        git(&s.work, &["commit", "-q", "--allow-empty", "-m", "three"]);
        s.push("push refs/heads/fix:refs/heads/fix");
        let items = s.items();
        assert_eq!(items.items.len(), 1);
        let held = items.items[0].question.clone().unwrap().held.unwrap();
        assert!(held.detail.contains("three"), "{}", held.detail);
    }

    #[test]
    fn a_push_asks_on_the_item_of_its_pull_request() {
        let s = set("pull", "ask");
        git(&s.work, &["push", "-q", "origin", "fix"]);
        let head = git(&s.work, &["rev-parse", "fix"]);
        let bare = Path::new(&s.url);
        git(bare, &["update-ref", "refs/pull/8/head", &head]);
        git(bare, &["update-ref", "refs/pull/11/head", "main"]);
        git(&s.work, &["commit", "-q", "--allow-empty", "-m", "three"]);
        let repo = {
            let mut parts = s.url.trim_end_matches(".git").rsplit('/');
            let (name, owner) = (parts.next().unwrap(), parts.next().unwrap());
            format!("{owner}/{name}")
        };
        let items = store::items(&s.gate.root, "pip");
        for n in [11, 8] {
            let link = crate::bots::item::Link {
                kind: LinkKind::PullRequest,
                target: format!("{repo}#{n}"),
                title: None,
            };
            let by = crate::bots::item::By::Bot;
            items
                .edit(|i| {
                    let n = i.add("Fix it", None, None, by, 1).unwrap();
                    (true, i.link(n, link, by, 1).unwrap())
                })
                .unwrap();
        }
        s.push("push refs/heads/fix:refs/heads/fix");
        let items = s.items();
        assert_eq!(items.items.len(), 2);
        assert_eq!(items.get(1).unwrap().status, Status::Planned);
        assert_eq!(items.get(2).unwrap().status, Status::WaitingOnYou);
    }

    #[test]
    fn alone_it_goes_through_and_never_it_does_not() {
        let s = set("alone", "own");
        assert!(
            s.push("push refs/heads/fix:refs/heads/fix")
                .contains("ok refs/heads/fix")
        );
        assert_eq!(s.there(), "fix two\nmain one");
        assert!(s.items().items.is_empty());
        let s = set("never", "push=never");
        assert!(
            s.push("push refs/heads/fix:refs/heads/fix")
                .contains("error refs/heads/fix")
        );
        assert!(s.items().items.is_empty(), "it asks nothing");
        assert_eq!(s.there(), "main one");
    }

    #[test]
    fn on_its_own_it_still_asks_for_main_a_tag_or_a_branch_gone() {
        let s = set("still", "own");
        s.push("push refs/heads/fix:refs/heads/fix");
        for (spec, text) in [
            (
                "push refs/heads/fix:refs/heads/main",
                "Push 1 commit straight to main?",
            ),
            ("push HEAD:refs/tags/v1", "Push refs/tags/v1?"),
            ("push :refs/heads/fix", "Delete the branch fix on GitHub?"),
        ] {
            assert!(s.push(spec).contains("error "), "{spec}");
            let shown = s
                .items()
                .items
                .iter()
                .filter_map(|i| Some(i.question.as_ref()?.shown()))
                .collect::<Vec<_>>();
            assert!(shown.contains(&text.to_string()), "{shown:?}");
        }
        assert_eq!(s.there(), "fix two\nmain one");
    }

    #[test]
    fn what_replaces_does_so_only_over_what_was_there() {
        let s = set("lease", "ask");
        git(&s.work, &["push", "-q", "origin", "fix"]);
        git(&s.work, &["commit", "-q", "--amend", "-m", "better"]);
        s.push("push +refs/heads/fix:refs/heads/fix");
        let q = s.items().items[0].question.clone().unwrap();
        assert_eq!(q.shown(), "Replace fix on GitHub with the version here?");
        // Someone else pushes before the person answers.
        git(&s.work, &["checkout", "-q", "-B", "other", "origin/fix"]);
        git(&s.work, &["commit", "-q", "--allow-empty", "-m", "theirs"]);
        git(&s.work, &["push", "-q", "origin", "other:fix"]);
        assert!(q.held.unwrap().run().is_err());
        assert!(s.there().contains("fix theirs"));
    }

    #[test]
    fn a_push_on_this_computer_is_no_ones_business() {
        let s = set("here", "tell");
        let gate = Gate {
            is_here,
            root: s.gate.root.clone(),
            bot: None,
            session: None,
        };
        let s = Set { gate, ..s };
        assert!(
            s.push("push refs/heads/fix:refs/heads/fix")
                .contains("ok refs/heads/fix")
        );
        for url in [
            "https://github.com/a/b",
            "git@github.com:a/b",
            "ssh://h/a",
            "//srv/a",
        ] {
            assert!(!is_here(url), "{url}");
        }
        for url in ["/a/b.git", "C:/a", "../b.git", "file:///a"] {
            assert!(is_here(url), "{url}");
        }
    }

    #[test]
    fn a_session_of_no_known_bot_sends_nothing() {
        let mut s = set("nobody", "own");
        s.gate.bot = Some("ghost".into());
        assert!(
            s.push("push refs/heads/fix:refs/heads/fix")
                .contains("error ")
        );
        s.gate.bot = None;
        assert!(s.gh(&["pr", "merge", "41"]).is_err());
        assert!(s.gh(&["pr", "view", "41"]).is_ok(), "reading is free");
    }

    #[test]
    fn a_comment_is_held_with_its_words_as_they_were() {
        let s = set("comment", "ask");
        let file = s.work.join("body.md");
        std::fs::write(&file, "Fixed in 1234.").unwrap();
        let name = file.display().to_string();
        let told = s.gh(&["pr", "comment", "41", "-F", &name]).unwrap_err();
        assert!(told.contains("#1 in Pip's tasks"), "{told}");
        std::fs::write(&file, "Something else").unwrap();
        let held = *s.items().items[0].question.clone().unwrap().held.unwrap();
        assert_eq!(held.detail, "Fixed in 1234.");
        let Todo::Run { args, stdin, .. } = &held.todo else {
            panic!("{held:?}");
        };
        assert_eq!(args[3..], ["--body-file", "-"]);
        assert_eq!(stdin.as_deref(), Some("Fixed in 1234."));
        // The same again asks once; another one asks on its own.
        std::fs::write(&file, "Fixed in 1234.").unwrap();
        s.gh(&["pr", "comment", "41", "-F", &name]).unwrap_err();
        assert_eq!(s.items().items.len(), 1);
        s.gh(&["pr", "comment", "42", "-b", "Hi"]).unwrap_err();
        assert_eq!(s.items().items.len(), 2);
        assert!(s.gh(&["auth", "token"]).is_err());
    }

    #[test]
    fn fields_from_files_are_read_and_the_rest_stays() {
        let args = |s: &str| s.split(' ').map(String::from).collect::<Vec<_>>();
        let read = |f: &str| (f == "q.txt").then(|| "text".to_string());
        let (got, _) = pin(&args("api graphql -F query=@q.txt -F n=5"), None, &read);
        assert_eq!(got, args("api graphql -f query=text -F n=5"));
        let (got, stdin) = pin(&args("workflow run x -F who=me"), None, &read);
        assert_eq!((got, stdin), (args("workflow run x -F who=me"), None));
        let (got, stdin) = pin(&args("api x --input=q.txt"), None, &read);
        assert_eq!(got, args("api x --input -"));
        assert_eq!(stdin.as_deref(), Some("text"));
    }

    #[test]
    fn the_persons_own_git_rules_do_not_get_around_it() {
        let s = set("rules", "ask");
        let push_url = |remote: &str| {
            let rules = git_rules(std::slice::from_ref(&s.work)).unwrap();
            let out = crate::platform::command("git")
                .arg("-C")
                .arg(&s.work)
                .args(["remote", "get-url", "--push", remote])
                .env("GIT_CONFIG_PARAMETERS", rules)
                .output()
                .unwrap();
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };
        git(&s.work, &["remote", "add", "gh", "https://github.com/a/b"]);
        assert_eq!(push_url("gh"), "arakun-held::https://github.com/a/b");
        let rule = "url.git@github.com:.pushInsteadOf";
        git(&s.work, &["config", rule, "https://github.com/"]);
        assert_eq!(push_url("gh"), "arakun-held::git@github.com:a/b");
        git(&s.work, &["config", "remote.gh.pushurl", "ssh://h/it's"]);
        assert_eq!(push_url("gh"), "arakun-held::ssh://h/it's");
        git(
            &s.work,
            &["config", "remote.gh.pushurl", "https://github.com/a/b"],
        );
        assert!(git_rules(std::slice::from_ref(&s.work)).is_err());
    }
}
