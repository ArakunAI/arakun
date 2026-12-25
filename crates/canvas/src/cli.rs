//! `arakun canvas …`: the design canvas for agents and scripts, without the window. Each
//! command is one or two calls to the canvas backend (`super::client`) and prints one
//! line per thing; `--json` prints the server's JSON instead. `shot` renders a frame here
//! with lienzo, so a screenshot is a PNG on disk and its path, not an image in a chat.
//!
//! The help text is what agents read instead of a tool schema: keep it complete and short.
//! Each group of commands keeps its code and its help in a file of its own under `cli/`;
//! this one puts the help together and sends each command to its group.

use std::sync::LazyLock;

use serde_json::Value;

use super::client::{self, Client};

mod args;
mod brief;
mod comp;
mod el;
mod guide;
mod images;
mod known;
mod log;
mod lookup;
mod open;
mod page;
mod read;
mod scene;
mod share;
mod sheet;
mod shot;
mod table;
mod undrawn;
mod up;
mod versions;
mod write;

use args::{Args, need_point, need_seq, need_size, one_pos, parse, parse_point, stdin_text};
pub use open::request as open_request;

use lookup::{For, applied, canvas_id, canvas_state, fetch_frame, find_page, frame_canvas, learn};
use table::{num, size, table};

/// The words after `arakun canvas` this module answers; anything else opens the tab.
pub const COMMANDS: &[&str] = &[
    "ls", "show", "pages", "cat", "tokens", "log", "comp", "shot", "create", "new", "put", "edit",
    "apply", "mv", "rm", "dup", "page", "share", "unshare", "access", "up", "find", "el", "set",
    "mv-el", "rm-el", "dup-el", "guide", "scene", "brief", "decide", "open", "snapshot", "drop",
    "help",
];

/// The overview's first line.
const TITLE: &str = "arakun canvas — design canvases on canvas.arakun.ai, for agents and scripts\n";

/// The overview's sections: a heading, then the lines of each group in this order.
const SECTIONS: &[(&str, &[&str])] = &[
    (
        "Read",
        &[
            read::HELP,
            brief::HELP_READ,
            log::HELP,
            comp::HELP_READ,
            shot::HELP,
            open::HELP,
        ],
    ),
    (
        "Write",
        &[
            share::HELP,
            versions::HELP,
            write::HELP,
            page::HELP,
            comp::HELP_WRITE,
            brief::HELP_WRITE,
            up::HELP,
        ],
    ),
    (
        "Elements (paths like 1.0.5 come from find; <frame>:<path> works too)",
        &[el::HELP],
    ),
    (
        "Scenes (animations as Rhai scripts of isometric shapes)",
        &[scene::HELP],
    ),
    ("Help", &[guide::HELP, HELP_HELP]),
];

/// The overview's own line under "Help".
const HELP_HELP: &str = "  <command> --help                    a command's flags\n";

/// The overview's last lines, after a blank one.
const FOOTER: &str = "\
<canvas>: id or name. <page>: id, name or number. <frame>: id; --canvas C saves
a lookup. --json: the server's JSON. Exit 0 ok, 1 failed, 2 bad usage.
Uses the Arakun session of the app (sign in there). ARAKUN_CANVAS_URL: server.
arakun canvas <folder|file|url> opens the Canvas tab in the app instead.
";

/// `arakun canvas --help`: every command on a line or two, by section.
static HELP: LazyLock<String> = LazyLock::new(|| {
    let mut out = format!("{TITLE}\n");
    for (heading, groups) in SECTIONS {
        out.push_str(heading);
        out.push('\n');
        for lines in *groups {
            out.push_str(lines);
        }
    }
    out.push('\n');
    out.push_str(FOOTER);
    out
});

/// Each group's command help, as `help <command>` prints it.
const COMMAND_HELP: &[&[(&str, &str)]] = &[
    read::COMMAND_HELP,
    brief::COMMAND_HELP,
    log::COMMAND_HELP,
    comp::COMMAND_HELP,
    shot::COMMAND_HELP,
    share::COMMAND_HELP,
    versions::COMMAND_HELP,
    write::COMMAND_HELP,
    page::COMMAND_HELP,
    up::COMMAND_HELP,
    el::COMMAND_HELP,
    scene::COMMAND_HELP,
    guide::COMMAND_HELP,
    open::COMMAND_HELP,
    &[(
        "help",
        "arakun canvas help [command]\n  This help, or a command's.\n",
    )],
];

/// Whether `arakun canvas <args>` is a command here rather than a source for the tab.
pub fn handles(args: &[String]) -> bool {
    match args.first() {
        None => true,
        Some(a) => arakun_core::cli::is_help(a) || COMMANDS.contains(&a.as_str()),
    }
}

/// Runs `arakun canvas <args>`; the exit code.
pub fn run(args: &[String]) -> i32 {
    let json = args.iter().any(|a| a == "--json");
    let args: Vec<String> = args.iter().filter(|a| *a != "--json").cloned().collect();
    let mut ctx = Ctx {
        json,
        client: None,
        known: known::Known::default(),
        out: std::io::stdout().lock(),
    };
    let done = dispatch(&mut ctx, &args);
    ctx.known.save();
    match done {
        Ok(()) => 0,
        Err(Fail::Usage(cmd, why)) => {
            if !why.is_empty() {
                eprintln!("arakun canvas {cmd}: {why}");
            }
            eprint!("usage: {}", command_help(cmd).unwrap_or(HELP.as_str()));
            2
        }
        Err(Fail::Client(e)) => {
            eprintln!("arakun canvas: {e}");
            1
        }
        Err(Fail::Msg(m)) => {
            eprintln!("arakun canvas: {m}");
            1
        }
    }
}

#[derive(Debug)]
enum Fail {
    /// Bad arguments: the message and the command whose usage to print.
    Usage(&'static str, String),
    Client(client::Error),
    Msg(String),
}

impl From<client::Error> for Fail {
    fn from(e: client::Error) -> Fail {
        Fail::Client(e)
    }
}

type Res<T = ()> = Result<T, Fail>;

struct Ctx<W: std::io::Write> {
    json: bool,
    client: Option<Client>,
    /// Ids earlier runs learned; loaded with the client made from the app's session.
    known: known::Known,
    out: W,
}

impl<W: std::io::Write> Ctx<W> {
    /// The client, made on first use: help, guide and local shots need no session.
    fn client(&mut self) -> Res<&Client> {
        if self.client.is_none() {
            let client = Client::from_env()?;
            self.known = known::Known::load(&client);
            self.client = Some(client);
        }
        Ok(self.client.as_ref().expect("just set"))
    }

    /// The ids earlier runs learned, which come with the client.
    fn known(&mut self) -> Res<&mut known::Known> {
        self.client()?;
        Ok(&mut self.known)
    }

    fn print(&mut self, text: &str) -> Res {
        self.out
            .write_all(text.as_bytes())
            .map_err(|e| Fail::Msg(format!("could not write the output: {e}")))
    }

    fn json(&mut self, v: &Value) -> Res {
        self.print(&format!("{v}\n"))
    }
}

fn command_help(cmd: &str) -> Option<&'static str> {
    COMMAND_HELP
        .iter()
        .flat_map(|group| group.iter())
        .find(|(c, _)| *c == cmd)
        .map(|(_, h)| *h)
}

/// The command's name as a `'static` for usage messages.
fn static_name(cmd: &str) -> &'static str {
    COMMANDS
        .iter()
        .copied()
        .find(|c| *c == cmd)
        .unwrap_or("help")
}

fn dispatch<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    let Some((cmd, rest)) = args.split_first() else {
        return ctx.print(&HELP);
    };
    if arakun_core::cli::is_help(cmd) {
        return ctx.print(&HELP);
    }
    let name = static_name(cmd);
    if rest.iter().any(|a| arakun_core::cli::is_help(a)) && name != "help" {
        return ctx.print(command_help(name).unwrap_or(HELP.as_str()));
    }
    match name {
        "help" => match rest {
            [] => ctx.print(&HELP),
            [c] => match command_help(c) {
                Some(h) => ctx.print(h),
                None => Err(Fail::Usage("help", format!("no command {c}"))),
            },
            _ => Err(Fail::Usage("help", String::new())),
        },
        "guide" => guide::guide(ctx, rest),
        "scene" => scene::scene(ctx, rest),
        "ls" => read::ls(ctx, rest),
        "show" => read::show(ctx, rest),
        "pages" => read::pages(ctx, rest),
        "cat" => read::cat(ctx, rest),
        "tokens" => read::tokens(ctx, rest),
        "brief" => brief::brief(ctx, rest),
        "decide" => brief::decide(ctx, rest),
        "log" => log::log(ctx, rest),
        "comp" => comp::comp(ctx, rest),
        "shot" => shot::shot(ctx, rest),
        "create" => share::create(ctx, rest),
        "share" => share::share(ctx, rest),
        "unshare" => share::unshare(ctx, rest),
        "access" => share::access(ctx, rest),
        "snapshot" => versions::snapshot(ctx, rest),
        "drop" => versions::drop_canvas(ctx, rest),
        "new" => write::new_frame(ctx, rest),
        "put" => write::put(ctx, rest),
        "edit" => write::edit(ctx, rest),
        "apply" => write::apply(ctx, rest),
        "mv" => write::mv(ctx, rest),
        "rm" => write::rm(ctx, rest),
        "dup" => write::dup(ctx, rest),
        "find" => el::find(ctx, rest),
        "el" => el::el(ctx, rest),
        "set" => el::set(ctx, rest),
        "mv-el" => el::mv_el(ctx, rest),
        "rm-el" => el::rm_el(ctx, rest),
        "dup-el" => el::dup_el(ctx, rest),
        "page" => page::page(ctx, rest),
        "up" => up::up(ctx, rest),
        "open" => open::open(ctx, rest),
        _ => Err(Fail::Usage("help", format!("no command {cmd}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::CanvasState;
    use lookup::find_canvas;
    use serde_json::json;

    pub(super) fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    pub(super) fn state() -> CanvasState {
        serde_json::from_value(json!({
            "id": "cv1", "name": "Demo App", "seq": 16,
            "pages": [{"id": "p1", "name": "Page 1"}, {"id": "p2", "name": "Onboarding"}],
            "frames": [
                {"id": "f1", "page": "p1", "name": "Home", "kind": "html", "x": 0, "y": 0, "w": 1440, "h": 900, "z": 0, "locked": false, "bytes": 104393, "rev": 3},
                {"id": "f22", "page": "p1", "name": "Settings", "kind": "html", "x": 1540, "y": -20.5, "w": 390, "h": 844, "z": 1, "locked": true, "bytes": 900, "rev": 4},
                {"id": "f3", "page": "p2", "name": "Intro", "kind": "scene", "x": 0, "y": 0, "w": 800, "h": 600, "z": 0, "locked": false, "bytes": 3000, "rev": 5}
            ],
            "components": [{"id": "c1", "name": "AgentCard", "signature": "AgentCard(name)", "frame": "f1", "instances": 4, "bytes": 0}],
            "tokens": [
                {"name": "--bg", "type": "color", "value": "#000", "themes": {"light": "#fff"}, "description": null},
                {"name": "--r", "type": "radius", "value": "4px", "themes": {}, "description": null}
            ],
            "themes": ["light", "night"]
        }))
        .unwrap()
    }

    #[test]
    fn handles_its_commands_and_leaves_sources_to_the_tab() {
        assert!(handles(&[]));
        assert!(handles(&s(&["--help"])));
        assert!(handles(&s(&["ls"])));
        assert!(handles(&s(&["edit", "f1"])));
        assert!(handles(&s(&["open", "Demo App", "--frame", "f1"])));
        assert!(!handles(&s(&["--stats"])));
        assert!(!handles(&s(&["./canvas.json"])));
        assert!(!handles(&s(&["https://doop.arakun.dev/c/x"])));
    }

    #[test]
    fn every_command_has_help() {
        for c in COMMANDS {
            assert!(command_help(c).is_some(), "{c}");
        }
        for (c, _) in COMMAND_HELP.iter().flat_map(|group| group.iter()) {
            assert!(COMMANDS.contains(c), "{c} has help but is not in COMMANDS");
        }
        assert!(HELP.lines().all(|l| l.chars().count() <= 80));
    }

    /// The help of every command, as printed, against `cli/help.snap`. Run with
    /// `ARAKUN_BLESS=1` to write it after changing the help on purpose.
    #[test]
    fn help_matches_the_snapshot() {
        let mut calls = vec![vec![], s(&["--help"]), s(&["help"])];
        for c in COMMANDS {
            calls.push(s(&["help", c]));
            calls.push(s(&[c, "--help"]));
        }
        let mut got = String::new();
        for args in calls {
            let mut ctx = Ctx {
                json: false,
                client: None,
                known: Default::default(),
                out: Vec::new(),
            };
            let res = dispatch(&mut ctx, &args);
            got.push_str("==== arakun canvas");
            for a in &args {
                got.push_str(&format!(" {a}"));
            }
            got.push('\n');
            got.push_str(&String::from_utf8(ctx.out).unwrap());
            if let Err(e) = res {
                got.push_str(&format!("{e:?}\n"));
            }
        }
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/cli/help.snap");
        if arakun_core::env_flag::on("ARAKUN_BLESS") {
            std::fs::write(&path, &got).unwrap();
            return;
        }
        let want = std::fs::read_to_string(&path).unwrap_or_default();
        assert!(
            got == want,
            "arakun canvas help changed; if on purpose, write src/canvas/cli/help.snap with \
             `ARAKUN_BLESS=1 cargo test --no-default-features --features canvas --bin arakun \
             canvas::cli`"
        );
    }

    #[test]
    fn help_and_guide_need_no_session() {
        let mut ctx = Ctx {
            json: false,
            client: None,
            known: Default::default(),
            out: Vec::new(),
        };
        dispatch(&mut ctx, &s(&["edit", "--help"])).unwrap();
        dispatch(&mut ctx, &s(&["guide", "ops"])).unwrap();
        let out = String::from_utf8(ctx.out).unwrap();
        assert!(out.starts_with("arakun canvas edit <frame>"));
        assert!(out.contains("patch_html"));
        assert!(ctx.client.is_none());
    }

    /// Against the real backend, with the app's session: ARAKUN_CANVAS_E2E=<canvas name>
    /// (made when missing and kept for the next run; `arakun canvas drop` deletes it).
    /// Adds a frame, edits, reads and shoots it, saves a version, then deletes the frame.
    #[test]
    fn end_to_end_against_the_backend() {
        let Some(name) = std::env::var("ARAKUN_CANVAS_E2E")
            .ok()
            .filter(|v| !v.is_empty())
        else {
            eprintln!("skipped: set ARAKUN_CANVAS_E2E=<canvas name> to run against the backend");
            return;
        };
        let run_cmd = |args: &[&str]| -> String {
            let mut ctx = Ctx {
                json: false,
                client: None,
                known: Default::default(),
                out: Vec::new(),
            };
            dispatch(&mut ctx, &s(args)).unwrap_or_else(|e| panic!("{args:?}: {e:?}"));
            String::from_utf8(ctx.out).unwrap()
        };
        let list = Client::from_env().unwrap().canvases().unwrap().value;
        let canvas = match find_canvas(&list, &name) {
            Ok(c) => c.id,
            Err(_) => run_cmd(&["create", &name])
                .split_whitespace()
                .next()
                .unwrap()
                .to_string(),
        };
        let ops = std::env::temp_dir().join(format!("{name}.jsonl"));
        std::fs::write(
            &ops,
            "{\"op\":\"create_frame\",\"name\":\"E2E\",\"w\":300,\"h\":200,\"html\":\"<body style='margin:0;background:#fff'><h1>Old</h1></body>\"}\n",
        )
        .unwrap();
        let out = run_cmd(&["apply", ops.to_str().unwrap(), "--canvas", &canvas]);
        let frame = out.split_whitespace().nth(2).unwrap().to_string();
        let out = run_cmd(&[
            "edit",
            &frame,
            "--canvas",
            &canvas,
            "--find",
            "Old",
            "--replace",
            "New",
        ]);
        assert!(out.starts_with("ok 1 edit"), "{out}");
        let out = run_cmd(&["cat", &frame, "--canvas", &canvas]);
        assert!(out.contains("<h1>New</h1>"), "{out}");
        // one element: found by its text, changed by its path, read back
        let out = run_cmd(&["find", &frame, "new", "--canvas", &canvas]);
        assert!(out.starts_with("1.0  h1  "), "{out}");
        let out = run_cmd(&[
            "set",
            &frame,
            "1.0",
            "--style",
            "color=f00",
            "--canvas",
            &canvas,
        ]);
        assert!(
            out.contains("color:#ff0000") && out.contains("ok seq"),
            "{out}"
        );
        let out = run_cmd(&["el", &frame, "1.0", "--canvas", &canvas]);
        assert!(out.contains("style=\"color:#f00\""), "{out}");
        let out = run_cmd(&["dup", &frame, "--canvas", &canvas]);
        let copy = out.split_whitespace().next().unwrap().to_string();
        let out = run_cmd(&["find", "--canvas", &canvas, "--css", "h1[style]"]);
        assert!(out.contains(&format!("{copy}:1.0")), "{out}");
        run_cmd(&["rm", &copy, "--canvas", &canvas, "--yes"]);
        let out = run_cmd(&["shot", &frame, "--canvas", &canvas, "--scale", "2"]);
        assert!(out.contains(" 600x400 "), "{out}");
        let out = run_cmd(&["show", &canvas]);
        assert!(out.contains(&frame), "{out}");
        let out = run_cmd(&["snapshot", &canvas, "--label", "e2e"]);
        assert!(out.contains(" seq "), "{out}");
        run_cmd(&["rm", &frame, "--canvas", &canvas, "--yes"]);
        let _ = std::fs::remove_file(ops);
    }
}
