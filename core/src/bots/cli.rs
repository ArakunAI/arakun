//! `arakun bot`: bots, their items and their automations from a shell. A bot's own sessions use
//! it to keep their items; the person can
//! too. It works on the files, so it needs no window.
//!
//! A session of a bot has `ARAKUN_BOT` set to the bot's id; elsewhere
//! `--bot <name>` says which bot. Changes made with `ARAKUN_BOT` set are the
//! bot's in the item's history, the rest the person's.

use std::path::Path;

use super::automation_cli;
use super::group_cli;
use super::item::{By, Choice, Group, Item, Link, LinkKind, Move, Question, Quote, Status, Wait};
use super::record::Bot;
use super::remote::{self, NotAdded};
use super::service::{Access, Account, Connection, LINEAR, Services, State, Tool};
use super::store;
use crate::secret::Secret;

pub const HELP: &str = "\
arakun bot ls                     the bots on this computer
arakun bot show [<bot>]           one bot's settings and folder
arakun bot create <name> [--for <what it's for>] [the flags of set]
                                  make a bot (experimental)
arakun bot set [--name <name>] [--for <what it's for>]
                  [--autonomy tell|ask|own|<act>=<level>,…]
                  [--repo <owner/name>[=<folder>]]… [--no-repos] [--agent <id>]
                  [--connect <service>[=read|ask]]… [--disconnect <service>]…
                                  change a bot. What it may do alone: tell
                                  (nothing), ask (the default: it works here and
                                  asks before anything leaves this computer) or
                                  own (asks only to merge or delete); or each of
                                  code, push, comment, open, merge, delete as
                                  never, ask or alone. --connect lets it use a
                                  service of `services`: it reads there, and asks
                                  before anything else (ask, the default) or is
                                  refused it (read)
arakun bot services [--refresh]   the services a bot can be connected to, and
                                  their tools: those you signed in to in Arakun,
                                  and those in your Claude Code, for bots on it
arakun bot services add <name or address> [--key-stdin]
                                  sign in to a service in your browser, once for
                                  every bot; or with a key, read from the
                                  standard input
arakun bot services remove <name> sign out of it, and take it from every bot
arakun bot on|off                 turn it on or off; off, it keeps everything
                                  and runs nothing
arakun bot delete <bot>           delete it with its items, automations and
                                  memory
arakun bot chat [--new] [<prompt>]
                                  open its Home Chat in the window, and send
                                  <prompt> there; --new starts a fresh one
arakun bot item add <title> [--done-means <text>] [--description <text>]
arakun bot item list [--all]      its items by group; --all adds the closed ones
arakun bot item show <n>
arakun bot item set <n> [--status <status>]
                  [--ask <question> [--option \"<o> => <what you do then>\"]…
                   [--quote \"<where from> => <words or diff lines>\"]…]
                  [--wait <reason> [--until <date>]] [--title <text>]
                  [--done-means <text>] [--description <text>]
                                  statuses: planned, working, waiting,
                                  waiting-on-you, done, canceled; --ask means
                                  waiting-on-you and --wait means waiting
arakun bot item comment <n> <text>
arakun bot item answer <n> <text> answer the question it waits on you for
arakun bot item decided <n> <choice>
                                  the bot read your decision in your message
arakun bot item link <n> <pr|issue|url|file|session|automation> <target> [--title <text>]
arakun bot item done <n> [--note <text>]
arakun bot item cancel <n> [--note <text>]
arakun bot item snooze <n> --until <YYYY-MM-DD> | --days <n>
arakun bot give <member> <what to do> [--title <a few words>] [--item <n>]
                                  a leader gives a bot of its group work; what
                                  comes of it goes back to the leader
arakun bot give --task <n> <text> go on with a task: an answer, or changes
arakun bot group                  the groups, and who does what in them
arakun bot group new <name> --leader <bot> --member <bot>…
arakun bot group set <name> [--name <name>] [--leader <bot>]
                  [--member <bot>]… [--max-work <n>]
                                  the members named are all it has then;
                                  --max-work is how many pieces of work one
                                  request may take (12)
arakun bot group stop <n>         stop a task
arakun bot group delete <name>    the bots stay, each on its own
arakun bot automation create --name <name> --prompt <what to do> <when>
                  [--runs-in home|new] [--precheck <command>] [--off]
                                  <when> is one or both of
                                  --every hour|day|weekday|<day> --at <HH:MM>
                                    (or --cron \"<m h dom mon dow>\")
                                  --on \"<event> [filter=value]…\" (repeats)
                                  or a wait that runs a single time:
                                  --once [--by <time>] [--on …], where <time> is
                                  45m, 2h, 17:00 or \"2026-12-24 09:00\"
arakun bot automation trigger-options
                                  the events and their filters
arakun bot automation list | show <n>
arakun bot automation update <n> [the flags of create] [--no-schedule]
                  [--no-events] [--no-precheck]
arakun bot automation on|off|delete|run <n>
arakun bot automation runs [<n>]  what ran, newest first
arakun bot automation cancel <run>
arakun bot watch-pr <owner/repo#n> [--by <time>] [--prompt <what to do>]
                                  wake once, on the first thing that happens to
                                  it or after 2 hours
arakun bot memory                 what it remembered lately, newest first
arakun bot memory undo <n>        take one of those back
arakun bot limit <n>|none         runs a day it may start on its own (20)
A bot's sessions know their bot; elsewhere add --bot <name>.";

const DAY: u64 = 24 * 60 * 60;

#[derive(Debug, PartialEq, Eq)]
pub enum Fail {
    /// Wrong words: the help follows.
    Usage(String),
    /// Right words, but it could not be done.
    Error(String),
}

pub(super) fn usage(m: impl Into<String>) -> Fail {
    Fail::Usage(m.into())
}

pub(super) fn error(m: impl ToString) -> Fail {
    Fail::Error(m.to_string())
}

/// What a command says while they are off.
pub const OFF: &str = "bots are off; the person turns them on in Settings › Bots";

/// Runs `arakun bot <args>` and returns its exit code.
pub fn main(args: &[String]) -> i32 {
    let asks_help = args
        .first()
        .is_none_or(|a| a.trim_start_matches('-') == "help");
    if !asks_help && !crate::settings::bots() {
        eprintln!("arakun bot: {OFF}");
        return 1;
    }
    // A bot's worker counts as the bot: what only the person may change is
    // not its either.
    let env_bot = std::env::var(super::session::ENV_VAR)
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(super::gate::held_bot);
    match run(
        args,
        &store::root(),
        env_bot.as_deref(),
        crate::model::unix_now(),
    ) {
        Ok(out) => {
            if !out.is_empty() {
                println!("{out}");
            }
            0
        }
        Err(Fail::Usage(m)) => {
            if m.is_empty() {
                println!("{HELP}");
                return 0;
            }
            eprintln!("arakun bot: {m}\n\n{HELP}");
            2
        }
        Err(Fail::Error(m)) => {
            eprintln!("arakun bot: {m}");
            1
        }
    }
}

/// Flags and the words between them.
#[derive(Default)]
pub(super) struct Args {
    words: Vec<String>,
    flags: Vec<(String, String)>,
    switches: Vec<String>,
}

/// Flags that take none.
const SWITCHES: &[&str] = &[
    "--all",
    "--once",
    "--off",
    "--no-schedule",
    "--no-events",
    "--no-precheck",
    "--no-repos",
    "--refresh",
    "--key-stdin",
];

/// Flags that take a value; `--option` and `--on` may repeat.
const VALUED: &[&str] = &[
    "--bot",
    "--for",
    "--done-means",
    "--description",
    "--title",
    "--status",
    "--ask",
    "--option",
    "--quote",
    "--wait",
    "--until",
    "--note",
    "--days",
    "--name",
    "--prompt",
    "--every",
    "--at",
    "--cron",
    "--on",
    "--by",
    "--runs-in",
    "--precheck",
    "--autonomy",
    "--repo",
    "--agent",
    "--task",
    "--item",
    "--leader",
    "--member",
    "--max-work",
    "--connect",
    "--disconnect",
];

impl Args {
    fn parse(args: &[String]) -> Result<Args, Fail> {
        let mut out = Args::default();
        let mut it = args.iter();
        while let Some(a) = it.next() {
            if SWITCHES.contains(&a.as_str()) {
                out.switches.push(a.clone());
            } else if a == "-h" || a == "--help" || a == "help" {
                return Err(usage(""));
            } else if VALUED.contains(&a.as_str()) {
                let v = it
                    .next()
                    .ok_or_else(|| usage(format!("{a} needs a value")))?;
                out.flags.push((a.clone(), v.clone()));
            } else if a.starts_with("--") {
                return Err(usage(format!("unknown flag {a}")));
            } else {
                out.words.push(a.clone());
            }
        }
        Ok(out)
    }

    pub(super) fn has(&self, switch: &str) -> bool {
        self.switches.iter().any(|s| s == switch)
    }

    pub(super) fn get(&self, flag: &str) -> Option<&str> {
        self.flags
            .iter()
            .rev()
            .find(|(f, _)| f == flag)
            .map(|(_, v)| v.as_str())
    }

    pub(super) fn all_of(&self, flag: &str) -> Vec<String> {
        self.flags
            .iter()
            .filter(|(f, _)| f == flag)
            .map(|(_, v)| v.clone())
            .collect()
    }
}

pub fn run(args: &[String], root: &Path, env_bot: Option<&str>, now: u64) -> Result<String, Fail> {
    let a = Args::parse(args)?;
    let words: Vec<&str> = a.words.iter().map(String::as_str).collect();
    let by = if env_bot.is_some() {
        By::Bot
    } else {
        By::Person
    };
    match words.as_slice() {
        [] => Err(usage("")),
        ["ls"] => Ok(ls(root, now)),
        ["create", name @ ..] if !name.is_empty() => {
            // Else a bot could make one that may do more than itself.
            only_person(by, "makes a bot")?;
            // Read before the bot is made, so a wrong flag makes none.
            let set = settings(root, &a)?;
            let bot = store::create(root, &name.join(" "), a.get("--for").unwrap_or(""), now)
                .and_then(|b| store::change(root, &b.id, set))
                .map_err(error)?;
            Ok(format!(
                "made {} ({})\n{}",
                bot.name,
                bot.id,
                store::dir(root, &bot.id).display()
            ))
        }
        ["set"] => {
            only_person(by, "changes a bot's settings")?;
            let bot = pick(root, &a, env_bot)?;
            let (name, identity) = (a.get("--name"), a.get("--for"));
            let set = settings(root, &a)?;
            store::change(root, &bot.id, |b| {
                if let Some(n) = name {
                    b.name = n.to_string();
                }
                if let Some(i) = identity {
                    b.identity = i.to_string();
                }
                set(b);
            })
            .map(|b| show(root, &b))
            .map_err(error)
        }
        [state @ ("on" | "off")] => {
            only_person(by, "turns a bot on or off")?;
            let bot = pick(root, &a, env_bot)?;
            let on = *state == "on";
            store::change(root, &bot.id, |b| b.active = on)
                .map(|_| String::new())
                .map_err(error)
        }
        ["delete", who] => {
            only_person(by, "deletes a bot")?;
            let bot = store::find(root, who).ok_or_else(|| error(format!("no bot named {who}")))?;
            store::delete(root, &bot.id)
                .map(|()| format!("deleted {}", bot.name))
                .map_err(error)
        }
        ["services"] => {
            let again = a.has("--refresh");
            if again {
                for site in store::sites(root).load().sites {
                    if let Err(e) = remote::look(root, &site.service()) {
                        eprintln!("arakun: {}: {e}", site.name);
                    }
                }
            }
            let known = store::services(root).load();
            // Not everyone has Claude Code: the rest is still worth listing.
            if (again || known.looked == 0)
                && let Err(e) = super::service::look(root)
            {
                eprintln!("arakun: could not look at your Claude Code: {e}");
            }
            Ok(services(&store::services(root).load()))
        }
        ["services", "add", which] => {
            only_person(by, "signs in to services")?;
            let key = match a.has("--key-stdin") {
                true => Some(key_from(std::io::stdin().lock())?),
                false => None,
            };
            add_service(root, which, key)
        }
        ["services", "remove", which] => {
            only_person(by, "signs out of services")?;
            let known = store::services(root).load();
            let own = known.find(which).filter(|s| s.account == Account::Arakun);
            let own =
                own.ok_or_else(|| error(format!("you are not signed in to {which} in Arakun")))?;
            remote::remove(root, &own.name)
                .map(|()| format!("signed out of {}", own.label()))
                .map_err(error)
        }
        ["show"] => Ok(show(root, &pick(root, &a, env_bot)?)),
        ["show", who] => {
            let bot = store::find(root, who).ok_or_else(|| error(format!("no bot named {who}")))?;
            Ok(show(root, &bot))
        }
        ["give", rest @ ..] => {
            let bot = pick(root, &a, env_bot)?;
            group_cli::give(root, &bot, rest, &a, now)
        }
        ["group", rest @ ..] => group_cli::run(root, env_bot, rest, &a, now),
        ["item", rest @ ..] => {
            let bot = pick(root, &a, env_bot)?;
            if by == By::Bot {
                let session = std::env::var(crate::agent::SESSION_VAR).unwrap_or_default();
                group_cli::keeps_no_items(root, &session, rest)?;
            }
            item(root, &bot, rest, &a, by, now)
        }
        ["automation", rest @ ..] => {
            let bot = pick(root, &a, env_bot)?;
            automation_cli::run(root, &bot, rest, &a, now)
        }
        ["memory"] | ["memory", "ls" | "list"] => {
            let bot = pick(root, &a, env_bot)?;
            let all = super::memory::list(root, &bot.id);
            let row = |l: &super::memory::Learned| {
                let (new, says) = l.says();
                let how = match (l.undone, new) {
                    (true, _) => "undone",
                    (false, true) => "remembered",
                    (false, false) => "forgot",
                };
                format!("{:>3}  {how:<10} {says}", l.id)
            };
            Ok(all.iter().rev().map(row).collect::<Vec<_>>().join("\n"))
        }
        ["memory", "undo", n] => {
            only_person(by, "takes back what a bot remembered")?;
            let bot = pick(root, &a, env_bot)?;
            super::memory::undo(root, &bot.id, number(n)?)
                .map(|_| String::new())
                .map_err(error)
        }
        ["watch-pr", pr] => {
            let bot = pick(root, &a, env_bot)?;
            automation_cli::watch_pr(root, &bot, pr, &a, now)
        }
        ["limit", n] => {
            // What holds the bot back is not the bot's to change.
            only_person(by, "changes how many runs a day a bot has")?;
            let bot = pick(root, &a, env_bot)?;
            let max = match *n {
                "none" => None,
                n => Some(
                    n.parse::<u16>()
                        .map_err(|_| usage(format!("{n} is not a number of runs, or none")))?,
                ),
            };
            store::record(root, &bot.id)
                .edit(|b| (true, b.max_runs_a_day = max))
                .map_err(|e| error(format!("could not save {}: {e}", bot.name)))?;
            Ok(String::new())
        }
        [w, ..] => Err(usage(format!("unknown command {w}"))),
    }
}

/// What holds a bot back, or ends it, is not the bot's to change.
pub(super) fn only_person(by: By, does: &str) -> Result<(), Fail> {
    match by {
        By::Person | By::Arakun => Ok(()),
        By::Bot => Err(error(format!("only the person {does}; ask them"))),
    }
}

/// The settings the flags name, checked, as a change to make on a bot.
fn settings(root: &Path, a: &Args) -> Result<impl FnOnce(&mut Bot) + use<>, Fail> {
    let autonomy = a.get("--autonomy").map(String::from);
    // Its words are checked here; what single ones go over is the bot's.
    if let Some(s) = &autonomy {
        super::Autonomy::default().parse(s).map_err(usage)?;
    }
    let mut repos = Vec::new();
    for r in a.all_of("--repo") {
        let (name, path) = match r.split_once('=') {
            Some((name, path)) => (name, Some(path)),
            None => (r.as_str(), None),
        };
        if !super::event::is_repo(name) {
            return Err(usage(format!("{name} is not a repository (owner/name)")));
        }
        let path = path
            .map(|p| {
                crate::platform::canonicalize(p)
                    .ok()
                    .filter(|p| p.is_dir())
                    .ok_or_else(|| error(format!("{p} is not a folder")))
            })
            .transpose()?;
        repos.push(super::record::Repo {
            name: name.to_string(),
            path,
        });
    }
    let agent = a.get("--agent").map(String::from);
    if let Some(id) = &agent
        && crate::agent::AgentKind::from_id(id).id() != id
    {
        return Err(usage(format!("there is no agent {id}")));
    }
    let connect = connections(root, &a.all_of("--connect"))?;
    let known = store::services(root).load();
    let disconnect = a.all_of("--disconnect");
    let none = a.has("--no-repos");
    Ok(move |b: &mut Bot| {
        if let Some(Ok(new)) = autonomy.map(|s| b.autonomy.parse(&s)) {
            b.autonomy = new;
        }
        if none || !repos.is_empty() {
            b.repos = repos;
        }
        b.connections.retain(|c| {
            let named = |who: &String| {
                let who = who.trim();
                c.service.eq_ignore_ascii_case(who)
                    || known.label(&c.service).eq_ignore_ascii_case(who)
            };
            !disconnect.iter().any(named) && !connect.iter().any(|n| n.service == c.service)
        });
        b.connections.extend(connect);
        if let Some(id) = agent
            && b.agent.kind != id
        {
            // A model belongs to the agent it was picked for.
            b.agent = super::record::Agent {
                kind: id,
                ..Default::default()
            };
        }
    })
}

/// The connections in `named`, each `<service>` or `<service>=read|ask`.
/// Looks at the services again for one it does not know.
fn connections(root: &Path, named: &[String]) -> Result<Vec<Connection>, Fail> {
    let mut known = store::services(root).load();
    let mut out: Vec<Connection> = Vec::new();
    for n in named {
        let split = n.rsplit_once('=');
        let (who, access) = match split.and_then(|(who, a)| Some((who, Access::parse(a.trim())?))) {
            Some(both) => both,
            None if split.is_some() => {
                return Err(usage(format!("{n}: a connection is read or ask")));
            }
            None => (n.as_str(), Access::default()),
        };
        // Arakun's own, before a server of that name.
        if who.trim().eq_ignore_ascii_case("linear") {
            out.retain(|c| c.service != LINEAR);
            out.push(Connection {
                service: LINEAR.into(),
                access,
            });
            continue;
        }
        if known.find(who).is_none() {
            if let Some(k) = remote::find(who) {
                return Err(error(format!(
                    "you are not signed in to {}: run `arakun bot services add {}` first",
                    k.name, k.id
                )));
            }
            let none = format!("no service named {who}; `arakun bot services` lists them");
            known = super::service::look(root).map_err(|_| error(none))?;
        }
        let service = known.find(who).ok_or_else(|| {
            error(format!(
                "no service named {who}; `arakun bot services` lists them"
            ))
        })?;
        out.retain(|c| c.service != service.name);
        out.push(Connection {
            service: service.name.clone(),
            access,
        });
    }
    Ok(out)
}

/// The key in the first line of `input`: a flag would leave it in the shell's
/// history.
fn key_from(mut input: impl std::io::BufRead) -> Result<Secret, Fail> {
    let mut line = String::new();
    input.read_line(&mut line).map_err(error)?;
    match line.trim() {
        "" => Err(error("there was no key in the standard input")),
        key => Ok(key.to_string().into()),
    }
}

/// Signs in to `which`, one Arakun knows or an address, and waits for it.
fn add_service(root: &Path, which: &str, key: Option<Secret>) -> Result<String, Fail> {
    let url = match remote::find(which) {
        Some(k) => k.url.to_string(),
        None => remote::address(which).ok_or_else(|| {
            let known: Vec<_> = remote::KNOWN.iter().map(|k| k.id).collect();
            error(format!(
                "Arakun does not know {which}: give its address, or one of {}",
                known.join(", ")
            ))
        })?,
    };
    let open = |page: &str| {
        eprintln!("finish signing in in your browser: {page}");
        crate::platform::open(page);
    };
    match remote::add(root, &url, key, &|| false, open) {
        Ok(s) => Ok(format!(
            "added {} ({} tools). A bot uses it once you connect it: `arakun bot set --bot <bot> --connect {}`",
            s.label(),
            s.tools.len(),
            s.name
        )),
        Err(NotAdded::NeedsKey) => Err(error(format!(
            "{which} takes a key: make one in its settings and run this again with --key-stdin"
        ))),
        Err(NotAdded::WrongKey) => Err(error(format!("{which} did not take the key"))),
        Err(NotAdded::Canceled) => Ok(String::new()),
        Err(NotAdded::Failed(why)) => Err(error(why)),
    }
}

fn services(known: &Services) -> String {
    let linear = "Linear (with the key saved in Arakun)\n  reads: show, list\n  asks first: state, assign, comment".to_string();
    if known.services.is_empty() {
        return format!(
            "{linear}\nno others: sign in to one with `arakun bot services add <name>`. A bot on Claude Code can use those you have there too"
        );
    }
    let others = known.services.iter().map(|s| {
        let state = match s.state {
            State::Connected => "connected",
            State::Connecting => "still connecting",
            State::NeedsSignIn => "needs you to sign in",
            State::Failed => "did not connect",
        };
        let place = match s.account {
            Account::Arakun => "",
            _ => "in your Claude Code, ",
        };
        let mut line = format!("{} ({place}{state})", s.label());
        let of = |f: fn(&Tool) -> bool| {
            let names = s.tools.iter().filter(|t| f(t)).map(|t| t.name.as_str());
            names.collect::<Vec<_>>().join(", ")
        };
        for (says, names) in [
            ("reads", of(Tool::only_reads)),
            ("asks first", of(|t| !t.only_reads())),
        ] {
            if !names.is_empty() {
                line += &format!("\n  {says}: {names}");
            }
        }
        line
    });
    std::iter::once(linear)
        .chain(others)
        .collect::<Vec<_>>()
        .join("\n")
}

/// What the window needs for `arakun bot chat`: the bot's id, whether to
/// start a fresh Home Chat, and the prompt to send (empty: none). The bot is
/// checked here, so a wrong name fails without the window.
pub fn chat_args(args: &[String], root: &Path, env_bot: Option<&str>) -> Result<Vec<String>, Fail> {
    let fresh = args.iter().any(|a| a == "--new");
    let rest: Vec<String> = args.iter().filter(|a| *a != "--new").cloned().collect();
    let a = Args::parse(&rest)?;
    let bot = pick(root, &a, env_bot)?;
    let new = if fresh { "new" } else { "" };
    Ok(vec![bot.id, new.into(), a.words.join(" ")])
}

/// The bot the command is about: `--bot`, else the session's.
fn pick(root: &Path, a: &Args, env_bot: Option<&str>) -> Result<Bot, Fail> {
    let who = a
        .get("--bot")
        .or(env_bot)
        .ok_or_else(|| usage("which bot? add --bot <name>"))?;
    store::find(root, who).ok_or_else(|| error(format!("no bot named {who}")))
}

fn ls(root: &Path, now: u64) -> String {
    let bots = store::list(root);
    if bots.is_empty() {
        return "no bots yet: arakun bot create <name>".into();
    }
    bots.iter()
        .map(|b| {
            let items = store::items(root, &b.id).load();
            let open = items.items.iter().filter(|i| !i.status.is_closed()).count();
            let asks = items
                .items
                .iter()
                .filter(|i| Group::of(i, now, b.stale_after) == Group::WaitingOnYou)
                .count();
            let state = if b.active { "on" } else { "off" };
            let mut line = format!("{}  {}  {state}  {open} open", b.id, b.name);
            if asks > 0 {
                line += &format!(", {asks} waiting on you");
            }
            line
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn show(root: &Path, b: &Bot) -> String {
    let repos = match b.repos.is_empty() {
        true => "none".to_string(),
        false => b
            .repos
            .iter()
            .map(|r| match &r.path {
                Some(p) => format!("{} ({})", r.name, p.display()),
                None => r.name.clone(),
            })
            .collect::<Vec<_>>()
            .join(", "),
    };
    let services = match b.connections.is_empty() {
        true => "nothing else".to_string(),
        false => b
            .connections
            .iter()
            .map(|c| {
                format!(
                    "{} ({})",
                    super::service::label(&c.service),
                    c.access.word()
                )
            })
            .collect::<Vec<_>>()
            .join(", "),
    };
    let agent = [
        Some(b.agent.kind.as_str()),
        b.agent.model.as_deref(),
        b.agent.effort.as_deref(),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ");
    let stale = b
        .stale_after
        .map_or_else(|| "never".to_string(), |d| format!("{d} days"));
    [
        format!("{} ({})", b.name, b.id),
        format!(
            "for: {}",
            if b.identity.is_empty() {
                "-"
            } else {
                &b.identity
            }
        ),
        format!("state: {}", if b.active { "on" } else { "off" }),
        format!("agent: {agent}"),
        format!("may do alone: {}", b.autonomy.describe()),
        format!("repositories: {repos}"),
        format!("connected to: {services}"),
        format!("goes quiet after: {stale}"),
        format!(
            "runs a day: {}",
            b.max_runs_a_day
                .map_or_else(|| "no limit".to_string(), |n| format!("at most {n}"))
        ),
        format!("folder: {}", store::dir(root, &b.id).display()),
    ]
    .join("\n")
}

pub(super) fn number(s: &str) -> Result<u32, Fail> {
    s.trim_start_matches('#')
        .parse()
        .map_err(|_| usage(format!("{s} is not an item number")))
}

/// `YYYY-MM-DD` (midnight UTC) or an ISO 8601 stamp.
fn date(s: &str) -> Result<u64, Fail> {
    if let Some(t) = crate::when::parse_iso(s) {
        return Ok(t);
    }
    let mut parts = s.trim().split('-');
    let ymd = (|| {
        let y: i64 = parts.next()?.parse().ok()?;
        let m: i64 = parts.next()?.parse().ok()?;
        let d: i64 = parts.next()?.parse().ok()?;
        (parts.next().is_none() && (1..=12).contains(&m) && (1..=31).contains(&d))
            .then_some((y, m, d))
    })();
    let (y, m, d) = ymd.ok_or_else(|| usage(format!("{s} is not a date (YYYY-MM-DD)")))?;
    let days = crate::platform::days_from_civil(y, m, d);
    u64::try_from(days * DAY as i64).map_err(|_| usage(format!("{s} is before 1970")))
}

fn item(
    root: &Path,
    bot: &Bot,
    words: &[&str],
    a: &Args,
    by: By,
    now: u64,
) -> Result<String, Fail> {
    let file = store::items(root, &bot.id);
    // Runs `f` on the items under the file's lock and saves when it worked.
    let edit =
        |f: &mut dyn FnMut(&mut super::Items) -> Result<String, Fail>| -> Result<String, Fail> {
            file.edit(|items| {
                let out = f(items);
                (out.is_ok(), out)
            })
            .map_err(|e| error(format!("could not save the items: {e}")))?
        };
    match words {
        ["add", title @ ..] if !title.is_empty() => edit(&mut |items| {
            let n = items
                .add(
                    &title.join(" "),
                    a.get("--done-means"),
                    a.get("--description"),
                    by,
                    now,
                )
                .map_err(error)?;
            Ok(format!("#{n}"))
        }),
        ["list" | "ls"] => {
            let items = file.load();
            Ok(list(&items, bot.stale_after, now, a.has("--all")))
        }
        ["show", n] => {
            let n = number(n)?;
            let items = file.load();
            let item = items
                .get(n)
                .ok_or_else(|| error(format!("there is no item #{n}")))?;
            Ok(detail(item, bot.stale_after, now))
        }
        ["set", n] => {
            let n = number(n)?;
            let m = Move {
                question: a.get("--ask").map(|q| Question {
                    text: q.to_string(),
                    options: a
                        .all_of("--option")
                        .iter()
                        .map(|o| Choice::parse(o))
                        .collect(),
                    quotes: a
                        .all_of("--quote")
                        .iter()
                        .filter_map(|q| Quote::parse(q))
                        .collect(),
                    held: None,
                }),
                wait: a
                    .get("--wait")
                    .map(|r| -> Result<Wait, Fail> {
                        Ok(Wait {
                            reason: r.to_string(),
                            until: a.get("--until").map(date).transpose()?,
                        })
                    })
                    .transpose()?,
                note: a.get("--note").map(String::from),
            };
            let status = match a.get("--status") {
                Some(s) => {
                    Some(Status::parse(s).ok_or_else(|| usage(format!("unknown status {s}")))?)
                }
                None if m.question.is_some() => Some(Status::WaitingOnYou),
                None if m.wait.is_some() => Some(Status::Waiting),
                None => None,
            };
            let fields = ["--title", "--done-means", "--description"]
                .iter()
                .any(|f| a.get(f).is_some());
            if status.is_none() && !fields {
                return Err(usage("item set needs --status, --ask, --wait or a field"));
            }
            edit(&mut |items| {
                if fields {
                    items
                        .edit(
                            n,
                            a.get("--title"),
                            a.get("--done-means"),
                            a.get("--description"),
                            by,
                            now,
                        )
                        .map_err(error)?;
                }
                if let Some(s) = status {
                    items.set_status(n, s, m.clone(), by, now).map_err(error)?;
                }
                Ok(String::new())
            })
        }
        ["comment", n, text @ ..] if !text.is_empty() => {
            let n = number(n)?;
            edit(&mut |items| {
                items
                    .comment(n, &text.join(" "), by, now)
                    .map(|_| String::new())
                    .map_err(error)
            })
        }
        ["answer", n, text @ ..] if !text.is_empty() => {
            let n = number(n)?;
            edit(&mut |items| {
                items
                    .answer(n, &text.join(" "), now)
                    .map(|_| String::new())
                    .map_err(error)
            })
        }
        ["decided", n, text @ ..] if !text.is_empty() => {
            let n = number(n)?;
            edit(&mut |items| {
                items
                    .decided(n, &text.join(" "), now)
                    .map(|_| String::new())
                    .map_err(error)
            })
        }
        ["link", n, kind, target] => {
            let n = number(n)?;
            let kind =
                LinkKind::parse(kind).ok_or_else(|| usage(format!("unknown link kind {kind}")))?;
            let link = Link {
                kind,
                target: target.to_string(),
                title: a.get("--title").map(String::from),
            };
            edit(&mut |items| {
                items
                    .link(n, link.clone(), by, now)
                    .map(|_| String::new())
                    .map_err(error)
            })
        }
        [verb @ ("done" | "cancel"), n] => {
            let n = number(n)?;
            let to = if *verb == "done" {
                Status::Done
            } else {
                Status::Canceled
            };
            let m = Move {
                note: a.get("--note").map(String::from),
                ..Move::default()
            };
            edit(&mut |items| {
                items
                    .set_status(n, to, m.clone(), by, now)
                    .map(|_| String::new())
                    .map_err(error)
            })
        }
        ["snooze", n] => {
            let n = number(n)?;
            let until = match (a.get("--until"), a.get("--days")) {
                (Some(d), None) => date(d)?,
                (None, Some(d)) => {
                    let d: u64 = d
                        .parse()
                        .map_err(|_| usage(format!("{d} is not a number of days")))?;
                    now + d * DAY
                }
                _ => return Err(usage("snooze takes --until <date> or --days <n>")),
            };
            edit(&mut |items| {
                items
                    .snooze(n, until, by, now)
                    .map(|_| String::new())
                    .map_err(error)
            })
        }
        [] => Err(usage("item needs a command")),
        [w, ..] => Err(usage(format!("unknown item command {w}"))),
    }
}

fn row(i: &Item) -> String {
    let mut line = format!("  #{}  {}", i.number, i.title);
    match (&i.question, &i.wait) {
        (Some(q), _) => {
            line += &format!(" — {}", q.text);
            if q.held.is_some() {
                line += " [the person answers it in Arakun]";
            } else if !q.options.is_empty() {
                let labels: Vec<&str> = q.options.iter().map(|o| o.label.as_str()).collect();
                line += &format!(" [{}]", labels.join(" | "));
            }
        }
        (None, Some(w)) => line += &format!(" — waiting: {}", w.reason),
        _ if i.status == Status::Working => line += " (working)",
        _ => {}
    }
    line
}

fn list(items: &super::Items, stale_after: Option<u8>, now: u64, all: bool) -> String {
    let groups: Vec<String> = items
        .grouped(now, stale_after)
        .into_iter()
        .filter(|(g, _)| all || *g != Group::Closed)
        .map(|(g, rows)| {
            let mut s = g.word().to_string();
            for i in rows {
                s.push('\n');
                s += &row(i);
            }
            s
        })
        .collect();
    if groups.is_empty() {
        "no open items".into()
    } else {
        groups.join("\n")
    }
}

fn detail(i: &Item, stale_after: Option<u8>, now: u64) -> String {
    let mut out = vec![
        format!("#{}  {}", i.number, i.title),
        format!(
            "status: {} ({})",
            i.status.word(),
            Group::of(i, now, stale_after).word()
        ),
    ];
    if let Some(d) = &i.done_means {
        out.push(format!("done means: {d}"));
    }
    if let Some(d) = &i.description {
        out.push(format!("description: {d}"));
    }
    if let Some(q) = &i.question {
        out.push(format!("asks: {}", q.text));
        for quote in &q.quotes {
            out.push(format!("  {}:", quote.from));
            out.extend(quote.text.lines().map(|l| format!("  > {l}")));
        }
        for o in &q.options {
            let does = o.does.as_deref().map(|d| format!(": {d}"));
            out.push(format!("  - {}{}", o.label, does.unwrap_or_default()));
        }
        if let Some(h) = &q.held {
            out.extend(h.command().map(|c| format!("  {c}")));
            out.extend(h.detail.lines().map(|l| format!("  > {l}")));
        }
    }
    if let Some(w) = &i.wait {
        out.push(format!("waits on: {}", w.reason));
    }
    if let Some(t) = i.snoozed_until.filter(|t| *t > now) {
        out.push(format!("snoozed until: {}", crate::when::clock(t)));
    }
    if let Some(n) = &i.note {
        out.push(format!("note: {n}"));
    }
    for l in &i.links {
        let title = l
            .title
            .as_deref()
            .map(|t| format!("  {t}"))
            .unwrap_or_default();
        out.push(format!("link: {} {}{title}", l.kind.word(), l.target));
    }
    for c in &i.comments {
        let who = match c.by {
            By::Bot => "bot",
            By::Arakun => "arakun",
            By::Person => "you",
        };
        out.push(format!("{who}: {}", c.text));
    }
    out.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn chat_names_the_bot_and_keeps_the_prompt() {
        let t = crate::stored::tests::scratch("bots-cli-chat_names_the_bot_and_keeps_the_prompt");
        let root = t.as_path();
        store::create(root, "PR caretaker", "", 1).unwrap();
        let words = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            chat_args(
                &words(&["--bot", "pr caretaker", "look", "at", "#41"]),
                root,
                None
            )
            .unwrap(),
            ["pr-caretaker", "", "look at #41"]
        );
        assert_eq!(
            chat_args(&words(&["--new"]), root, Some("pr-caretaker")).unwrap(),
            ["pr-caretaker", "new", ""]
        );
        assert!(matches!(chat_args(&[], root, None), Err(Fail::Usage(_))));
        assert!(matches!(
            chat_args(&words(&["--bot", "nope"]), root, None),
            Err(Fail::Error(_))
        ));
    }

    fn tmp(name: &str) -> PathBuf {
        crate::stored::tests::scratch(&format!("bots-cli-{name}"))
    }

    fn go(root: &Path, bot: Option<&str>, line: &str) -> Result<String, Fail> {
        let args: Vec<String> = shell_words(line);
        run(&args, root, bot, 1_000_000)
    }

    /// Splits on spaces, keeping "quoted words" together.
    fn shell_words(line: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut cur = String::new();
        let mut quoted = false;
        for c in line.chars() {
            match c {
                '"' => quoted = !quoted,
                ' ' if !quoted => {
                    if !cur.is_empty() {
                        out.push(std::mem::take(&mut cur));
                    }
                }
                c => cur.push(c),
            }
        }
        if !cur.is_empty() {
            out.push(cur);
        }
        out
    }

    #[test]
    fn the_person_changes_a_bot_and_the_bot_does_not() {
        let r = tmp("settings");
        go(
            &r,
            None,
            "create Pip --for PRs --autonomy ask,push=alone --agent codex",
        )
        .unwrap_err();
        assert!(store::list(&r).is_empty(), "a wrong flag makes no bot");
        go(&r, None, "create Pip --autonomy push=alone --agent codex").unwrap();
        let bot = || store::find(&r, "pip").unwrap();
        assert_eq!(bot().autonomy.describe().matches("alone").count(), 2);
        assert_eq!(bot().agent.kind, "codex");

        go(
            &r,
            None,
            r#"set --bot pip --name "PR caretaker" --repo a/b --repo c/d --autonomy tell"#,
        )
        .unwrap();
        assert_eq!(
            (bot().id.as_str(), bot().name.as_str()),
            ("pip", "PR caretaker")
        );
        assert_eq!(bot().repo_names(), ["a/b", "c/d"]);
        assert_eq!(bot().autonomy.describe(), "tell");
        go(&r, None, "set --bot pip --no-repos").unwrap();
        assert!(bot().repos.is_empty());
        go(&r, None, "off --bot pip").unwrap();
        assert!(!bot().active);

        for line in [
            "set --autonomy own",
            "on",
            "delete pip",
            "limit none",
            "create Friend --autonomy own",
        ] {
            assert!(
                matches!(go(&r, Some("pip"), line), Err(Fail::Error(m)) if m.contains("only the person")),
                "{line}"
            );
        }
        assert_eq!(store::list(&r).len(), 1);
        go(&r, None, r#"delete "pr caretaker""#).unwrap();
        assert!(store::list(&r).is_empty());
    }

    #[test]
    fn a_bot_keeps_its_items_from_the_command_line() {
        let r = tmp("items");
        go(
            &r,
            None,
            r#"create Pip --for "Looks after my pull requests""#,
        )
        .unwrap();
        assert_eq!(
            go(
                &r,
                Some("pip"),
                r#"item add Fix #3131 --done-means "checks green""#
            ),
            Ok("#1".into())
        );
        go(
            &r,
            Some("pip"),
            r#"item set 1 --ask "Allow the lint?" --option "Allow it" --option "Split it""#,
        )
        .unwrap();
        let list = go(&r, Some("pip"), "item list").unwrap();
        assert_eq!(
            list,
            "waiting on you\n  #1  Fix #3131 — Allow the lint? [Allow it | Split it]"
        );
        // The person answers from a terminal of their own.
        go(&r, None, "item answer #1 split it --bot Pip").unwrap();
        let items = store::items(&r, "pip").load();
        let item = items.get(1).unwrap();
        assert_eq!(item.status, Status::Working);
        assert_eq!(item.comments[0].by, By::Person);
        assert_eq!(item.history[0].by, By::Bot);
    }

    #[test]
    fn without_a_bot_it_asks_which() {
        let r = tmp("which");
        go(&r, None, "create Pip").unwrap();
        assert_eq!(
            go(&r, None, "item list"),
            Err(Fail::Usage("which bot? add --bot <name>".into()))
        );
        assert_eq!(
            go(&r, Some("ghost"), "item list"),
            Err(Fail::Error("no bot named ghost".into()))
        );
    }

    #[test]
    fn mistakes_say_what_is_wrong() {
        let r = tmp("mistakes");
        go(&r, None, "create Pip").unwrap();
        let pip = Some("pip");
        assert!(matches!(go(&r, pip, "item set 1"), Err(Fail::Usage(_))));
        assert!(matches!(go(&r, pip, "item show x"), Err(Fail::Usage(_))));
        assert_eq!(
            go(&r, pip, "item show 4"),
            Err(Fail::Error("there is no item #4".into()))
        );
        go(&r, pip, "item add a").unwrap();
        assert_eq!(
            go(&r, pip, "item set 1 --status waiting"),
            Err(Fail::Error(
                "waiting needs what it waits on (--wait)".into()
            ))
        );
        assert!(matches!(go(&r, pip, "item frob 1"), Err(Fail::Usage(_))));
        assert!(matches!(
            go(&r, pip, "item add a --nope"),
            Err(Fail::Usage(_))
        ));
        // A failed change leaves the file as it was.
        assert_eq!(
            store::items(&r, "pip").load().get(1).unwrap().history.len(),
            1
        );
    }

    #[test]
    fn closed_items_show_only_with_all() {
        let r = tmp("closed");
        go(&r, None, "create Pip").unwrap();
        let pip = Some("pip");
        go(&r, pip, "item add a").unwrap();
        go(&r, pip, r#"item done 1 --note "merged""#).unwrap();
        assert_eq!(go(&r, pip, "item list"), Ok("no open items".into()));
        assert_eq!(go(&r, pip, "item list --all"), Ok("closed\n  #1  a".into()));
        assert!(go(&r, pip, "item show 1").unwrap().contains("note: merged"));
    }

    #[test]
    fn snooze_takes_a_date_or_days() {
        let r = tmp("snooze");
        go(&r, None, "create Pip").unwrap();
        let pip = Some("pip");
        go(&r, pip, "item add a").unwrap();
        go(&r, pip, "item snooze 1 --days 2").unwrap();
        assert_eq!(
            store::items(&r, "pip").load().get(1).unwrap().snoozed_until,
            Some(1_000_000 + 2 * DAY)
        );
        go(&r, pip, "item snooze 1 --until 2030-01-02").unwrap();
        assert_eq!(
            store::items(&r, "pip").load().get(1).unwrap().snoozed_until,
            Some(1_893_542_400)
        );
        assert!(matches!(
            go(&r, pip, "item snooze 1 --until 2030-13-02"),
            Err(Fail::Usage(_))
        ));
        assert!(matches!(go(&r, pip, "item snooze 1"), Err(Fail::Usage(_))));
    }

    #[test]
    fn ls_counts_what_waits_on_you() {
        let r = tmp("ls");
        assert_eq!(
            go(&r, None, "ls"),
            Ok("no bots yet: arakun bot create <name>".into())
        );
        go(&r, None, "create Pip").unwrap();
        go(&r, Some("pip"), "item add a").unwrap();
        go(&r, Some("pip"), r#"item set 1 --ask "ok?""#).unwrap();
        assert_eq!(
            go(&r, None, "ls"),
            Ok("pip  Pip  on  1 open, 1 waiting on you".into())
        );
    }

    #[test]
    fn links_are_kept_once() {
        let r = tmp("links");
        go(&r, None, "create Pip").unwrap();
        let pip = Some("pip");
        go(&r, pip, "item add a").unwrap();
        go(&r, pip, "item link 1 pr ArakunAI/arakun#3131").unwrap();
        go(
            &r,
            pip,
            r#"item link 1 pr ArakunAI/arakun#3131 --title "feat(bots)""#,
        )
        .unwrap();
        assert!(matches!(
            go(&r, pip, "item link 1 nope x"),
            Err(Fail::Usage(_))
        ));
        let show = go(&r, pip, "item show 1").unwrap();
        assert!(show.contains("link: pr ArakunAI/arakun#3131  feat(bots)"));
        assert_eq!(
            store::items(&r, "pip").load().get(1).unwrap().links.len(),
            1
        );
    }

    #[test]
    fn only_the_person_signs_in_and_out() {
        let r = tmp("services");
        go(&r, None, "create Pip").unwrap();
        for line in ["services add notion", "services remove notion"] {
            assert!(matches!(go(&r, Some("pip"), line), Err(Fail::Error(_))));
        }
        let why = |line: &str| match go(&r, None, line) {
            Err(Fail::Error(m)) => m,
            other => panic!("{other:?}"),
        };
        assert!(why("services add nobody").contains("context7"));
        assert!(why("services remove notion").contains("not signed in"));
        // One Arakun knows is not looked for in Claude Code.
        let first = why("set --bot pip --connect notion=read");
        assert!(first.contains("services add notion"), "{first}");
        let _ = std::fs::remove_dir_all(&r);
    }

    #[test]
    fn a_key_comes_from_the_first_line() {
        let key = |s: &str| key_from(s.as_bytes()).ok().map(|k| k.expose().to_string());
        assert_eq!(key("k3y\r\nmore").as_deref(), Some("k3y"));
        assert_eq!(key("\n"), None);
    }
}
