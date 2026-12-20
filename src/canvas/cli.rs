//! `arakun canvas …`: the design canvas for agents and scripts, without the window. Each
//! command is one or two calls to the canvas backend (`super::client`) and prints one
//! line per thing; `--json` prints the server's JSON instead. `shot` renders a frame here
//! with lienzo, so a screenshot is a PNG on disk and its path, not an image in a chat.
//!
//! The help text is what agents read instead of a tool schema: keep it complete and short.

use std::io::{IsTerminal as _, Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};

use super::client::{self, Applied, CanvasState, CanvasSummary, Client, Op, PageRef, Token};

mod el;
mod images;
mod sheet;

/// The words after `arakun canvas` this module answers; anything else opens the tab.
pub const COMMANDS: &[&str] = &[
    "ls", "show", "pages", "cat", "tokens", "comp", "shot", "create", "new", "put", "edit",
    "apply", "mv", "rm", "dup", "page", "share", "unshare", "access", "up", "find", "el", "set",
    "mv-el", "guide", "scene", "help",
];

const HELP: &str = "\
arakun canvas — design canvases on canvas.arakun.ai, for agents and scripts

Read
  ls                                  canvases: id frames pages size role name
  show <canvas> [--page P]            frames by page: id x,y wxh kb name
  pages <canvas>                      pages: # id frames name
  cat <frame>                         a frame's HTML to stdout
  tokens <canvas> [--css] [--theme T] design tokens, or CSS for a <style>
  comp ls|get <canvas> …              components
  shot <frame|file.html> [--scale 2] [--el <path> [--pad 16]] [-o out.png]
                                      render locally; prints path WxH size
  shot --page P --canvas C [--scale 0.5] [-o sheet.png]
                                      one contact sheet of the page's frames
Write
  create <name>                       new canvas; prints its id
  share <canvas> <github-id> --role editor|viewer
                                      give an account access (owner only)
  unshare <canvas> <github-id>        take it away
  access <canvas>                     who has access: account role
  new <canvas> --name N --size WxH [--at x,y] [--page P]
                                      < frame.html | --empty
  put <frame> < frame.html            replace the HTML
  edit <frame> --find A --replace B [--find C --replace D …]
                                      find/replace pairs, all or nothing
  new, put, edit: a local file in src= or url() is uploaded and rewritten to
  /assets/<hash>.<ext>; unknown /assets/ URLs warn (--strict: fail)
  apply <ops.jsonl|-> [--canvas C]    a batch of ops in one transaction
  mv <frame> [--at x,y] [--size WxH] [--page P]
  rm <frame> [--yes]
  dup <frame…> [--at x,y | --offset dx,dy] [--name N] [--page P]
                                      copies; prints: id x,y wxh name
  page new|rename|mv <canvas> …       pages
  comp new|set <canvas> …             components
  up <file…>                          upload images/fonts; prints URLs
Elements (paths like 1.0.5 come from find; <frame>:<path> works too)
  find <frame> <text> | --css SEL     path tag#id.class x,y wxh \"own text\"
  find --canvas C [--page P] <text>   every frame of it: frame:path …
  el <frame> <path> [--styles key|box|text|all] [--full]
                                      its HTML and computed styles
  set <frame> <path…> [--style p=v]… [--text T] [--attr n=v]…
                                      one patch; prints the new lines
  mv-el <frame> <path> --into <path> [--index N]
                                      move it in the HTML; prints its new path
  e.g. find F 'Sign in', then: set F 1.0.5 --style color=#f00
Scenes (animations as Rhai scripts of isometric shapes)
  scene new <canvas> --name N --size WxH [--at x,y] [--page P] < scene.rhai
  scene put <frame> < scene.rhai      replace a scene frame's script
  scene cat <frame>                   its script to stdout
  scene shot <frame|file.rhai> [--t S] [--scale 2] [-o out.png]
                                      one moment to PNG; prints path WxH size
Help
  guide [topic]                       how to write frames that render
  <command> --help                    a command's flags

<canvas>: id or name. <page>: id, name or number. <frame>: id; --canvas C saves
a lookup. --json: the server's JSON. Exit 0 ok, 1 failed, 2 bad usage.
Uses the Arakun session of the app (sign in there). ARAKUN_CANVAS_URL: server.
arakun canvas <folder|file|url> opens the Canvas tab in the app instead.
";

/// Each command's help: its usage lines, then what it prints.
const COMMAND_HELP: &[(&str, &str)] = &[
    (
        "ls",
        "arakun canvas ls\n  Canvases you can open: id frames pages size role name. A canvas you own can be\n  shared with `share`; `role` is yours (owner, editor or viewer).\n",
    ),
    (
        "show",
        "arakun canvas show <canvas> [--page P]\n  Frames grouped by page: id x,y wxh kb name ([locked], [scene] after).\n  --page: id, name or number from `pages`.\n",
    ),
    (
        "pages",
        "arakun canvas pages <canvas>\n  Pages in order: # id frames name.\n",
    ),
    (
        "cat",
        "arakun canvas cat <frame> [--canvas C]\n  The frame's HTML (a scene frame's Rhai), exactly as stored.\n",
    ),
    (
        "tokens",
        "arakun canvas tokens <canvas> [--css] [--theme T]\n  Tokens: name type value, after a line listing the themes.\n  --theme T: that theme's values. --css: a :root block and one\n  [data-doop-theme=\"T\"] block per theme, ready for a <style>.\n",
    ),
    (
        "comp",
        "arakun canvas comp ls <canvas>\narakun canvas comp get <canvas> <comp> [--html]\narakun canvas comp new <canvas> --name N [--signature S] [--description D]\n                       [--usage U] [--frame F] [< source.html]\narakun canvas comp set <canvas> <comp> [--name N] [same flags] [< source.html]\n  Components: HTML with {{prop}} placeholders, shown on a frame of their own.\n  ls: id instances name signature. get: signature, description, usage and source;\n  get --html: its frame's HTML instead.\n  The source comes from stdin when it is not a terminal.\n",
    ),
    (
        "shot",
        "arakun canvas shot <frame|file.html> [--scale S] [-o out.png] [--size WxH] [--canvas C]\n                   [--el <path> [--pad PX]]\n  Renders with lienzo on this machine (no browser) and prints: path WxH size.\n  Scale 1 by default (2 for @2x); the PNG goes to $TMPDIR/arakun-canvas/.\n  A local .html renders at --size (default 1440x900), assets from the server:\n  check a frame before you send it. --el: only the element at that path (from\n  find), its border box and --pad px around it (default 16), inside the frame.\n\
arakun canvas shot --page P --canvas C [--scale S] [-o sheet.png]\n  \
One contact sheet of every HTML frame on page P (id, name or number): frames\n  \
tiled top to bottom, left to right, each labeled with its frame id and name.\n  \
Scale 0.5 by default, a third of the bytes of a full-size PNG. Prints: path\n  \
WxH size, then one line per frame: id name. Scene frames are skipped.\n",
    ),
    (
        "share",
        "arakun canvas share <canvas> <github-id> --role editor|viewer\n  Gives that GitHub account access to the canvas (owner only); prints: account role.\n  <github-id> is the number (github.com/<login>'s id: `gh api users/<login> --jq .id`).\n  Run it again with the other role to change it. The account must already be let in\n  to canvas.arakun.ai; the server says so when it is not. Viewers read, editors edit.\n",
    ),
    (
        "unshare",
        "arakun canvas unshare <canvas> <github-id>\n  Takes that account's access away (owner only); prints: account role.\n  The only owner cannot be removed.\n",
    ),
    (
        "access",
        "arakun canvas access <canvas>\n  Who has access (owner only): account role, owners first.\n",
    ),
    (
        "create",
        "arakun canvas create <name> [--id ID]\n  A new canvas with one page; prints: id name page.\n",
    ),
    (
        "new",
        "arakun canvas new <canvas> --name N --size WxH [--at x,y] [--page P] [--strict]\n                   < frame.html | --empty\n  Adds an HTML frame; prints: id page x,y wxh seq.\n  The HTML comes on stdin; an empty stdin is an error. --empty makes a blank\n  frame instead and does not read stdin.\n  Without --at it goes right of the page's frames; without --page, on the first.\n  Pictures: see `put`.\n",
    ),
    (
        "put",
        "arakun canvas put <frame> [--canvas C] [--strict] < frame.html\n  Replaces the frame's HTML; prints the new seq.\n  Pictures (new, put and edit's --replace): a src=\"…\" or url(…) that names a file\n  here (absolute, ~/ or relative to the current folder) is uploaded, as `up`\n  does, and becomes /assets/<hash>.<ext>. A path that is no file, and an\n  /assets/ URL the server does not have, print a warning on stderr; --strict\n  makes any warning an error that changes nothing.\n",
    ),
    (
        "edit",
        "arakun canvas edit <frame> --find A --replace B [--find C --replace D …]\n                   [--canvas C] [--base SEQ] [--strict]\n  One patch_html with every pair, applied in order, all or nothing. Each find\n  must occur exactly once. --base SEQ: refuse if another client changed the\n  frame after SEQ. An empty --replace deletes. Pictures in --replace: see `put`.\n",
    ),
    (
        "apply",
        "arakun canvas apply <ops.jsonl|-> [--canvas C] [--base SEQ]\n  Ops, one JSON object per line (or a JSON array), in one transaction.\n  Prints: index op id per op, then the seq. Without --canvas, the canvas of\n  the first op's \"frame\". `arakun canvas guide ops` lists the ops.\n",
    ),
    (
        "mv",
        "arakun canvas mv <frame> [--at x,y] [--size WxH] [--page P] [--canvas C]\n  Moves, resizes and/or moves to another page, in one batch.\n",
    ),
    (
        "rm",
        "arakun canvas rm <frame> [--yes] [--canvas C]\n  Deletes a frame. Asks first; --yes skips that (required without a terminal).\n",
    ),
    (
        "dup",
        "arakun canvas dup <frame…> [--at x,y | --offset dx,dy] [--name N] [--page P]\n                  [--canvas C]\n  Copies frames (HTML or scene) in one batch; prints one line per copy:\n  id x,y wxh name. By default the copies go right of the frames level with them,\n  100 px apart, keeping their layout. --at: the copies' top-left. --offset: moved\n  by dx,dy. --name: the copy's name (one frame only; default \"<name> copy\").\n  --page: onto that page.\n",
    ),
    (
        "find",
        "arakun canvas find <frame> <text> [--limit N] [--canvas C]\n\
arakun canvas find <frame> --css SELECTOR [--limit N] [--canvas C]\n\
arakun canvas find --canvas C [--page P] <text> | --css SELECTOR [--limit N]\n  \
Elements whose own text holds <text> (any case), or that SELECTOR matches, in\n  \
document order; one line each: path tag#id.class x,y wxh \"text\". The path\n  \
(1.0.2: child indices from <html>) is what el, set, mv-el and shot --el take;\n  \
edits to style or text keep it. Selectors: tag * .class #id [attr] [attr=v]\n  \
(^= $= *= ~=) :first-child :last-child :only-child :nth-child(an+b|odd|even),\n  \
descendant (space), child (>) and lists (,). x,y wxh is the border box in the\n  \
frame's px. With --canvas and no frame, every HTML frame (of page P) is\n  \
searched and lines start with frame:path. 20 lines by default (--limit 0: all).\n  \
Nothing found exits 1.\n",
    ),
    (
        "el",
        "arakun canvas el <frame> <path> [--styles key|box|text|all] [--full] [--canvas C]\n  \
The element's line (as find prints it), its HTML as the frame has it (cut at\n  \
2000 bytes unless --full) and computed styles as prop:value. key (default): the\n  \
usual ones, initial values left out; box: layout; text: type; all: everything.\n  \
Colors print as hex.\n",
    ),
    (
        "set",
        "arakun canvas set <frame> <path…> [--style prop=value]… [--text T]\n                  \
[--attr name=value | --attr name=]… [--canvas C]\n\
arakun canvas set <frame>:<path>… [same flags]\n  \
Changes the elements at the paths (from find) in one patch_html of exactly\n  \
the bytes it changes: --style sets a declaration of the inline style (an\n  \
empty value removes it; a bare number is px for lengths, hex needs no #),\n  \
--text replaces the element's text (only an element without child\n  \
elements; a newline is a <br>), --attr sets an attribute (name= removes it).\n  \
Every path gets the same changes; frame:path targets may span frames of one\n  \
canvas, in one batch. Prints each element's new line with the computed value\n  \
of each property set (an inline style a stylesheet !important beats shows\n  \
here), then the seq. Paths stay valid after it.\n",
    ),
    (
        "mv-el",
        "arakun canvas mv-el <frame> <path> --into <path> [--index N] [--canvas C]\n  \
Moves the element's HTML into the element at --into, before its child N\n  \
(counted from 0 as they are now; default: after the last), as one patch. HTML\n  \
rules apply as when dragging in the Canvas tab: no block in a paragraph, list\n  \
items only in lists, nothing into itself. Prints the element's line at its new\n  \
path, then the seq. Other paths after it in the old or new parent shift.\n",
    ),
    (
        "page",
        "arakun canvas page new <canvas> --name N [--to POS]\narakun canvas page rename <canvas> <page> --name N\narakun canvas page mv <canvas> <page> --to POS\n  POS counts from 1, as `pages` numbers them. new prints: id name.\n",
    ),
    (
        "up",
        "arakun canvas up <file…> [--canvas C]\n  Uploads images or fonts (25 MB each); prints: url size name. The same bytes\n  give the same URL. Assets belong to your account: --canvas is optional.\n",
    ),
    (
        "guide",
        "arakun canvas guide [overview|html|edit|ops|comp|assets|scene|all]\n  Short guidance for writing frames that render. Default: overview and html.\n",
    ),
    (
        "scene",
        "arakun canvas scene new <canvas> --name N --size WxH [--at x,y] [--page P] < scene.rhai\n\
arakun canvas scene put <frame> [--canvas C] < scene.rhai\n\
arakun canvas scene cat <frame> [--canvas C]\n\
arakun canvas scene shot <frame|file.rhai> [--t SECONDS] [--scale S] [-o out.png]\n\
                         [--size WxH] [--canvas C]\n\
  Scene frames play a Rhai script of isometric shapes in the frame, at the\n\
  display's rate in the app. new and put run the whole loop here first and refuse a\n\
  script that fails; new without stdin starts from a small template. new prints:\n\
  id page x,y wxh seq. shot draws the moment --t seconds into the loop (default 0)\n\
  at --scale (default 1) to $TMPDIR/arakun-canvas/ and prints: path WxH size; a\n\
  local .rhai draws at --size (default 800x600). `guide scene` has the format.\n",
    ),
    (
        "help",
        "arakun canvas help [command]\n  This help, or a command's.\n",
    ),
];

const GUIDE: &str = include_str!("guide.txt");

/// Whether `arakun canvas <args>` is a command here rather than a source for the tab.
pub fn handles(args: &[String]) -> bool {
    match args.first() {
        None => true,
        Some(a) => crate::control::is_help(a) || COMMANDS.contains(&a.as_str()),
    }
}

/// Runs `arakun canvas <args>`; the exit code.
pub fn run(args: &[String]) -> i32 {
    let json = args.iter().any(|a| a == "--json");
    let args: Vec<String> = args.iter().filter(|a| *a != "--json").cloned().collect();
    let mut ctx = Ctx {
        json,
        client: None,
        out: std::io::stdout().lock(),
    };
    match dispatch(&mut ctx, &args) {
        Ok(()) => 0,
        Err(Fail::Usage(cmd, why)) => {
            if !why.is_empty() {
                eprintln!("arakun canvas {cmd}: {why}");
            }
            eprint!("usage: {}", command_help(cmd).unwrap_or(HELP));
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
    out: W,
}

impl<W: std::io::Write> Ctx<W> {
    /// The client, made on first use: help, guide and local shots need no session.
    fn client(&mut self) -> Res<&Client> {
        if self.client.is_none() {
            self.client = Some(Client::from_env()?);
        }
        Ok(self.client.as_ref().expect("just set"))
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
        return ctx.print(HELP);
    };
    if crate::control::is_help(cmd) {
        return ctx.print(HELP);
    }
    let name = static_name(cmd);
    if rest.iter().any(|a| crate::control::is_help(a)) && name != "help" {
        return ctx.print(command_help(name).unwrap_or(HELP));
    }
    match name {
        "help" => match rest {
            [] => ctx.print(HELP),
            [c] => match command_help(c) {
                Some(h) => ctx.print(h),
                None => Err(Fail::Usage("help", format!("no command {c}"))),
            },
            _ => Err(Fail::Usage("help", String::new())),
        },
        "guide" => guide(ctx, rest),
        "scene" => scene(ctx, rest),
        "ls" => ls(ctx, rest),
        "show" => show(ctx, rest),
        "pages" => pages(ctx, rest),
        "cat" => cat(ctx, rest),
        "tokens" => tokens(ctx, rest),
        "comp" => comp(ctx, rest),
        "shot" => shot(ctx, rest),
        "create" => create(ctx, rest),
        "share" => share(ctx, rest),
        "unshare" => unshare(ctx, rest),
        "access" => access(ctx, rest),
        "new" => new_frame(ctx, rest),
        "put" => put(ctx, rest),
        "edit" => edit(ctx, rest),
        "apply" => apply(ctx, rest),
        "mv" => mv(ctx, rest),
        "rm" => rm(ctx, rest),
        "dup" => dup(ctx, rest),
        "find" => el::find(ctx, rest),
        "el" => el::el(ctx, rest),
        "set" => el::set(ctx, rest),
        "mv-el" => el::mv_el(ctx, rest),
        "page" => page(ctx, rest),
        "up" => up(ctx, rest),
        _ => Err(Fail::Usage("help", format!("no command {cmd}"))),
    }
}

// ── arguments ───────────────────────────────────────────────────────────────

/// Arguments split into positionals, flags with a value (in order, repeats kept) and
/// flags without one.
#[derive(Debug, Default, PartialEq)]
struct Args {
    pos: Vec<String>,
    vals: Vec<(&'static str, String)>,
    flags: Vec<&'static str>,
}

impl Args {
    fn val(&self, name: &str) -> Option<&str> {
        self.vals
            .iter()
            .rev()
            .find(|(n, _)| *n == name)
            .map(|(_, v)| v.as_str())
    }

    fn has(&self, name: &str) -> bool {
        self.flags.contains(&name)
    }
}

fn alias(flag: &str) -> &str {
    match flag {
        "-o" => "--out",
        "-y" => "--yes",
        "-c" => "--canvas",
        "-p" => "--page",
        "-s" => "--size",
        "-n" => "--name",
        f => f,
    }
}

/// Parses `args` for a command that takes the flags `values` (with a value) and `bools`.
fn parse(
    cmd: &'static str,
    args: &[String],
    values: &[&'static str],
    bools: &[&'static str],
) -> Res<Args> {
    let mut out = Args::default();
    let mut it = args.iter();
    let mut only_pos = false;
    while let Some(a) = it.next() {
        if only_pos || !a.starts_with('-') || a == "-" || a.parse::<f64>().is_ok() {
            out.pos.push(a.clone());
            continue;
        }
        if a == "--" {
            only_pos = true;
            continue;
        }
        let (flag, inline) = match a.split_once('=') {
            Some((f, v)) if f.starts_with("--") => (f, Some(v.to_string())),
            _ => (a.as_str(), None),
        };
        let flag = alias(flag);
        if let Some(&name) = values.iter().find(|v| **v == flag) {
            let v = match inline {
                Some(v) => v,
                None => it
                    .next()
                    .cloned()
                    .ok_or_else(|| Fail::Usage(cmd, format!("{name} needs a value")))?,
            };
            out.vals.push((name, v));
        } else if let Some(&name) = bools.iter().find(|b| **b == flag) {
            out.flags.push(name);
        } else {
            return Err(Fail::Usage(cmd, format!("unknown flag {a}")));
        }
    }
    Ok(out)
}

/// `1440x900` (or `1440×900`) as (w, h).
fn parse_size(s: &str) -> Option<(f64, f64)> {
    let (w, h) = s.split_once(['x', 'X', '×'])?;
    let (w, h) = (w.trim().parse::<f64>().ok()?, h.trim().parse::<f64>().ok()?);
    (w.is_finite() && h.is_finite() && w > 0. && h > 0. && w <= 100_000. && h <= 100_000.)
        .then_some((w, h))
}

/// `120,-40` as (x, y).
fn parse_point(s: &str) -> Option<(f64, f64)> {
    let (x, y) = s.split_once(',')?;
    let (x, y) = (x.trim().parse::<f64>().ok()?, y.trim().parse::<f64>().ok()?);
    (x.is_finite() && y.is_finite()).then_some((x, y))
}

fn need_size(cmd: &'static str, a: &Args) -> Res<Option<(f64, f64)>> {
    a.val("--size")
        .map(|s| parse_size(s).ok_or_else(|| Fail::Usage(cmd, format!("--size {s}: expected WxH"))))
        .transpose()
}

fn need_point(cmd: &'static str, a: &Args) -> Res<Option<(f64, f64)>> {
    a.val("--at")
        .map(|s| parse_point(s).ok_or_else(|| Fail::Usage(cmd, format!("--at {s}: expected x,y"))))
        .transpose()
}

fn need_seq(cmd: &'static str, a: &Args) -> Res<Option<u64>> {
    a.val("--base")
        .map(|s| {
            s.parse()
                .map_err(|_| Fail::Usage(cmd, format!("--base {s}: expected a seq number")))
        })
        .transpose()
}

/// The find/replace pairs of `edit`, in order: every --find followed by its --replace.
fn edit_pairs(a: &Args) -> Result<Vec<(String, String)>, String> {
    let mut pairs = Vec::new();
    let mut find: Option<&str> = None;
    for (name, v) in &a.vals {
        match (*name, find) {
            ("--find", None) => {
                if v.is_empty() {
                    return Err("--find can't be empty".into());
                }
                find = Some(v);
            }
            ("--find", Some(_)) => return Err("each --find needs a --replace after it".into()),
            ("--replace", Some(f)) => {
                pairs.push((f.to_string(), v.clone()));
                find = None;
            }
            ("--replace", None) => return Err("--replace without a --find before it".into()),
            _ => {}
        }
    }
    if find.is_some() {
        return Err("the last --find has no --replace".into());
    }
    if pairs.is_empty() {
        return Err("give at least one --find A --replace B".into());
    }
    Ok(pairs)
}

/// Ops from a JSONL file (blank lines and `#` or `//` lines skipped) or a JSON array.
fn parse_ops(text: &str) -> Result<Vec<Value>, String> {
    let trimmed = text.trim_start();
    if trimmed.starts_with('[') {
        let v: Value = serde_json::from_str(trimmed).map_err(|e| format!("the JSON array: {e}"))?;
        let ops = v.as_array().cloned().unwrap_or_default();
        return check_ops(ops);
    }
    let mut ops = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
            continue;
        }
        let v: Value = serde_json::from_str(line).map_err(|e| format!("line {}: {e}", i + 1))?;
        ops.push(v);
    }
    check_ops(ops)
}

fn check_ops(ops: Vec<Value>) -> Result<Vec<Value>, String> {
    if ops.is_empty() {
        return Err("no ops in the input".into());
    }
    if ops.len() > 1000 {
        return Err(format!("{} ops; a batch takes at most 1000", ops.len()));
    }
    if let Some(i) = ops
        .iter()
        .position(|o| o.get("op").and_then(Value::as_str).is_none())
    {
        return Err(format!("op {i} has no \"op\" field"));
    }
    Ok(ops)
}

/// Stdin as text, or None when it is a terminal (nothing was piped in).
fn stdin_text() -> Res<Option<String>> {
    let mut stdin = std::io::stdin();
    if stdin.is_terminal() {
        return Ok(None);
    }
    let mut s = String::new();
    stdin
        .read_to_string(&mut s)
        .map_err(|e| Fail::Msg(format!("could not read stdin: {e}")))?;
    Ok(Some(s))
}

// ── formatting ──────────────────────────────────────────────────────────────

/// Rows as columns two spaces apart; the last column is not padded.
fn table(rows: &[Vec<String>]) -> String {
    let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
    let mut width = vec![0; cols];
    for r in rows {
        for (i, c) in r.iter().enumerate() {
            width[i] = width[i].max(c.chars().count());
        }
    }
    let mut out = String::new();
    for r in rows {
        let mut line = String::new();
        for (i, c) in r.iter().enumerate() {
            if i + 1 == r.len() {
                line.push_str(c);
            } else {
                line.push_str(c);
                line.extend(std::iter::repeat_n(' ', width[i] - c.chars().count() + 2));
            }
        }
        out.push_str(line.trim_end());
        out.push('\n');
    }
    out
}

/// A size in k (at least 1k) or M.
fn size(bytes: u64) -> String {
    if bytes < 1 << 20 {
        format!("{}k", bytes.div_ceil(1024).max(1))
    } else {
        format!("{:.1}M", bytes as f64 / (1 << 20) as f64)
    }
}

/// A coordinate: whole numbers without a point.
fn num(n: f64) -> String {
    if n.fract() == 0. && n.abs() < 1e15 {
        format!("{}", n as i64)
    } else {
        format!("{n:.1}")
    }
}

fn fmt_ls(list: &[CanvasSummary]) -> String {
    let mut rows = vec![vec![
        "id".into(),
        "frames".into(),
        "pages".into(),
        "size".into(),
        "role".into(),
        "name".into(),
    ]];
    for c in list {
        rows.push(vec![
            c.id.clone(),
            c.frames.to_string(),
            c.pages.to_string(),
            size(c.bytes),
            c.role.clone(),
            c.name.clone(),
        ]);
    }
    table(&rows)
}

fn fmt_show(state: &CanvasState, page: Option<&str>) -> String {
    let mut out = format!(
        "{} ({}) seq {} · {} pages · {} frames\n",
        state.name,
        state.id,
        state.seq,
        state.pages.len(),
        state.frames.len()
    );
    let pages: Vec<_> = state
        .pages
        .iter()
        .filter(|p| page.is_none_or(|id| id == p.id))
        .collect();
    // Every frame row goes through one table so the columns line up across pages;
    // the page lines go in between afterwards.
    let mut rows: Vec<Vec<String>> = vec![vec![
        "id".into(),
        "x,y".into(),
        "wxh".into(),
        "kb".into(),
        "name".into(),
    ]];
    let mut counts = Vec::new();
    for p in &pages {
        let frames: Vec<_> = state.frames.iter().filter(|f| f.page == p.id).collect();
        counts.push(frames.len());
        for f in frames {
            let mut name = f.name.clone();
            if f.kind != "html" {
                name.push_str(&format!(" [{}]", f.kind));
            }
            if f.locked {
                name.push_str(" [locked]");
            }
            rows.push(vec![
                f.id.clone(),
                format!("{},{}", num(f.x), num(f.y)),
                format!("{}x{}", num(f.w), num(f.h)),
                size(f.bytes),
                name,
            ]);
        }
    }
    let aligned = table(&rows);
    let mut lines = aligned.lines();
    if let Some(l) = lines.next() {
        out.push_str(l);
        out.push('\n');
    }
    for (p, n) in pages.iter().zip(counts) {
        let plural = if n == 1 { "" } else { "s" };
        out.push_str(&format!(
            "# page {} \"{}\" · {n} frame{plural}\n",
            p.id, p.name
        ));
        for l in lines.by_ref().take(n) {
            out.push_str(l);
            out.push('\n');
        }
    }
    out
}

fn fmt_pages(state: &CanvasState) -> String {
    let mut rows = vec![vec![
        "#".into(),
        "id".into(),
        "frames".into(),
        "name".into(),
    ]];
    for (i, p) in state.pages.iter().enumerate() {
        let n = state.frames.iter().filter(|f| f.page == p.id).count();
        rows.push(vec![
            (i + 1).to_string(),
            p.id.clone(),
            n.to_string(),
            p.name.clone(),
        ]);
    }
    table(&rows)
}

fn fmt_tokens(tokens: &[Token], themes: &[String], theme: Option<&str>) -> String {
    let mut out = String::new();
    if !themes.is_empty() {
        out.push_str(&format!("themes: {}\n", themes.join(" ")));
    }
    let rows: Vec<Vec<String>> = tokens
        .iter()
        .map(|t| {
            let v = theme
                .and_then(|th| t.themes.get(th))
                .unwrap_or(&t.value)
                .clone();
            vec![t.name.clone(), t.kind.clone(), v]
        })
        .collect();
    out.push_str(&table(&rows));
    out
}

/// The tokens as CSS, the way imported frames carry them: a `:root` block, then one
/// block per theme with the values that theme sets.
fn tokens_css(tokens: &[Token], themes: &[String]) -> String {
    let decl = |pairs: Vec<(&str, &str)>| {
        pairs
            .iter()
            .map(|(n, v)| format!("{n}:{v}"))
            .collect::<Vec<_>>()
            .join(";")
    };
    let mut out = format!(
        ":root{{{}}}\n",
        decl(
            tokens
                .iter()
                .map(|t| (t.name.as_str(), t.value.as_str()))
                .collect()
        )
    );
    for th in themes {
        let pairs: Vec<(&str, &str)> = tokens
            .iter()
            .filter_map(|t| t.themes.get(th).map(|v| (t.name.as_str(), v.as_str())))
            .collect();
        if pairs.is_empty() {
            continue;
        }
        out.push_str(&format!(
            ":root[data-doop-theme=\"{th}\"],[data-doop-theme=\"{th}\"]{{{}}}\n",
            decl(pairs)
        ));
    }
    out
}

fn fmt_comps(state: &CanvasState) -> String {
    let mut rows = vec![vec![
        "id".into(),
        "inst".into(),
        "name".into(),
        "signature".into(),
    ]];
    for c in &state.components {
        rows.push(vec![
            c.id.clone(),
            c.instances.to_string(),
            c.name.clone(),
            c.signature.clone().unwrap_or_default(),
        ]);
    }
    table(&rows)
}

/// `index op id` per op of an applied batch, then its seq.
fn fmt_applied(ops: &[Value], applied: &Applied) -> String {
    let rows: Vec<Vec<String>> = ops
        .iter()
        .enumerate()
        .map(|(i, o)| {
            vec![
                i.to_string(),
                o.get("op")
                    .and_then(Value::as_str)
                    .unwrap_or("?")
                    .to_string(),
                applied
                    .results
                    .get(i)
                    .and_then(|r| r.id.clone())
                    .unwrap_or_default(),
            ]
        })
        .collect();
    format!("{}ok seq {}\n", table(&rows), applied.seq)
}

/// A find text as an error quotes it: one line, at most 60 characters.
fn snippet(s: &str) -> String {
    let one: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() > 60 {
        format!("{}…", one.chars().take(60).collect::<String>())
    } else {
        one
    }
}

// ── lookups ─────────────────────────────────────────────────────────────────

/// A canvas by id or name (case-insensitive).
fn find_canvas(list: &[CanvasSummary], arg: &str) -> Res<CanvasSummary> {
    if let Some(c) = list.iter().find(|c| c.id == arg) {
        return Ok(c.clone());
    }
    let named: Vec<_> = list
        .iter()
        .filter(|c| c.name.eq_ignore_ascii_case(arg))
        .collect();
    match named.as_slice() {
        [c] => Ok((*c).clone()),
        [] => Err(Fail::Msg(format!(
            "no canvas {arg}; `arakun canvas ls` lists them"
        ))),
        _ => Err(Fail::Msg(format!(
            "{} canvases are named {arg}; use the id from `arakun canvas ls`",
            named.len()
        ))),
    }
}

fn canvas_id<W: std::io::Write>(ctx: &mut Ctx<W>, arg: &str) -> Res<String> {
    let list = ctx.client()?.canvases()?.value;
    Ok(find_canvas(&list, arg)?.id)
}

fn canvas_state<W: std::io::Write>(
    ctx: &mut Ctx<W>,
    arg: &str,
) -> Res<client::Answer<CanvasState>> {
    let id = canvas_id(ctx, arg)?;
    Ok(ctx.client()?.canvas(&id)?)
}

/// A page by id, name (case-insensitive) or number from 1.
fn find_page<'a>(state: &'a CanvasState, arg: &str) -> Res<&'a PageRef> {
    if let Some(p) = state.pages.iter().find(|p| p.id == arg) {
        return Ok(p);
    }
    if let Some(p) = state
        .pages
        .iter()
        .find(|p| p.name.eq_ignore_ascii_case(arg))
    {
        return Ok(p);
    }
    if let Ok(n) = arg.parse::<usize>()
        && let Some(p) = n.checked_sub(1).and_then(|i| state.pages.get(i))
    {
        return Ok(p);
    }
    Err(Fail::Msg(format!(
        "no page {arg} on {}; `arakun canvas pages {}` lists them",
        state.name, state.id
    )))
}

/// The canvas a frame is on: `--canvas`, or the server's index. A frame made a moment
/// ago may not be in the index yet, so a miss is asked again twice.
fn frame_canvas<W: std::io::Write>(ctx: &mut Ctx<W>, frame: &str, a: &Args) -> Res<String> {
    if let Some(c) = a.val("--canvas") {
        return canvas_id(ctx, c);
    }
    Ok(fetch_frame(ctx, frame, None)?.value.canvas)
}

fn fetch_frame<W: std::io::Write>(
    ctx: &mut Ctx<W>,
    frame: &str,
    canvas: Option<&str>,
) -> Res<client::Answer<client::Frame>> {
    let client = ctx.client()?;
    let mut tries = 0;
    loop {
        match client.frame(frame, canvas) {
            Err(client::Error::NotFound(_)) if canvas.is_none() && tries < 2 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(800));
            }
            r => return Ok(r?),
        }
    }
}

fn applied<W: std::io::Write>(ctx: &mut Ctx<W>, a: &client::Answer<Applied>) -> Res {
    if ctx.json {
        ctx.json(&a.json)
    } else {
        ctx.print(&format!("ok seq {}\n", a.value.seq))
    }
}

fn one_pos(cmd: &'static str, a: &Args, what: &str) -> Res<String> {
    match a.pos.as_slice() {
        [p] => Ok(p.clone()),
        [] => Err(Fail::Usage(cmd, format!("which {what}?"))),
        _ => Err(Fail::Usage(cmd, format!("one {what} only"))),
    }
}

// ── commands ────────────────────────────────────────────────────────────────

fn guide<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    let topic = match args {
        [] => None,
        [t] => Some(t.as_str()),
        _ => return Err(Fail::Usage("guide", String::new())),
    };
    let text = guide_text(topic)
        .ok_or_else(|| Fail::Usage("guide", format!("no topic {}", topic.unwrap_or_default())))?;
    ctx.print(&text)
}

/// The guide's sections: none → overview and html, `all` → every one.
fn guide_text(topic: Option<&str>) -> Option<String> {
    let sections: Vec<(&str, &str)> = GUIDE
        .split("## ")
        .filter(|s| !s.trim().is_empty())
        .filter_map(|s| s.split_once('\n'))
        .map(|(name, body)| (name.trim(), body))
        .collect();
    let pick = |names: &[&str]| {
        names
            .iter()
            .filter_map(|n| sections.iter().find(|(s, _)| s == n))
            .map(|(_, b)| b.trim_end().to_string() + "\n")
            .collect::<Vec<_>>()
            .join("\n")
    };
    match topic {
        None => Some(pick(&["overview", "html"])),
        Some("all") => Some(
            sections
                .iter()
                .map(|(_, b)| b.trim_end().to_string() + "\n")
                .collect::<Vec<_>>()
                .join("\n"),
        ),
        Some(t) if sections.iter().any(|(s, _)| *s == t) => Some(pick(&[t])),
        Some(_) => None,
    }
}

fn ls<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    parse("ls", args, &[], &[]).and_then(|a| {
        a.pos
            .is_empty()
            .then_some(())
            .ok_or(Fail::Usage("ls", "takes no arguments".into()))
    })?;
    let list = ctx.client()?.canvases()?;
    if ctx.json {
        ctx.json(&list.json)
    } else {
        ctx.print(&fmt_ls(&list.value))
    }
}

fn show<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    let a = parse("show", args, &["--page"], &[])?;
    let canvas = one_pos("show", &a, "canvas")?;
    let mut state = canvas_state(ctx, &canvas)?;
    let page = match a.val("--page") {
        Some(p) => Some(find_page(&state.value, p)?.id.clone()),
        None => None,
    };
    if ctx.json {
        if let Some(p) = &page
            && let Some(frames) = state.json.get_mut("frames").and_then(Value::as_array_mut)
        {
            frames.retain(|f| f.get("page").and_then(Value::as_str) == Some(p));
        }
        return ctx.json(&state.json);
    }
    ctx.print(&fmt_show(&state.value, page.as_deref()))
}

fn pages<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    let a = parse("pages", args, &[], &[])?;
    let canvas = one_pos("pages", &a, "canvas")?;
    let state = canvas_state(ctx, &canvas)?;
    if ctx.json {
        let pages = state.json.get("pages").cloned().unwrap_or(Value::Null);
        return ctx.json(&json!({"pages": pages}));
    }
    ctx.print(&fmt_pages(&state.value))
}

fn cat<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    let a = parse("cat", args, &["--canvas"], &[])?;
    let frame = one_pos("cat", &a, "frame")?;
    let canvas = match a.val("--canvas") {
        Some(c) => Some(canvas_id(ctx, c)?),
        None => None,
    };
    if ctx.json {
        let f = fetch_frame(ctx, &frame, canvas.as_deref())?;
        return ctx.json(&f.json);
    }
    let html = ctx.client()?.frame_source(&frame, canvas.as_deref())?;
    ctx.print(&html)
}

fn tokens<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    let a = parse("tokens", args, &["--theme"], &["--css"])?;
    let canvas = one_pos("tokens", &a, "canvas")?;
    let state = canvas_state(ctx, &canvas)?;
    let s = &state.value;
    if let Some(th) = a.val("--theme")
        && !s.themes.iter().any(|t| t == th)
    {
        return Err(Fail::Msg(format!(
            "no theme {th}; the themes are: {}",
            s.themes.join(" ")
        )));
    }
    if ctx.json {
        let pick = |k: &str| state.json.get(k).cloned().unwrap_or(Value::Null);
        return ctx.json(&json!({"tokens": pick("tokens"), "themes": pick("themes")}));
    }
    if a.has("--css") {
        return ctx.print(&tokens_css(&s.tokens, &s.themes));
    }
    ctx.print(&fmt_tokens(&s.tokens, &s.themes, a.val("--theme")))
}

const COMP_FLAGS: &[&str] = &[
    "--name",
    "--signature",
    "--description",
    "--usage",
    "--frame",
];

fn comp<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    let Some((sub, rest)) = args.split_first() else {
        return Err(Fail::Usage("comp", "ls, get, new or set?".into()));
    };
    match sub.as_str() {
        "ls" => {
            let a = parse("comp", rest, &[], &[])?;
            let canvas = one_pos("comp", &a, "canvas")?;
            let state = canvas_state(ctx, &canvas)?;
            if ctx.json {
                let c = state.json.get("components").cloned().unwrap_or(Value::Null);
                return ctx.json(&json!({"components": c}));
            }
            ctx.print(&fmt_comps(&state.value))
        }
        "get" => {
            let a = parse("comp", rest, &[], &["--html"])?;
            let [canvas, name] = a.pos.as_slice() else {
                return Err(Fail::Usage("comp", "comp get <canvas> <comp>".into()));
            };
            let canvas = canvas_id(ctx, canvas)?;
            // By id or exact name in one request; a name in another case needs the list.
            let found = match ctx.client()?.component(&canvas, name) {
                Err(client::Error::NotFound(_)) => {
                    let state = ctx.client()?.canvas(&canvas)?;
                    let id = find_comp(&state.value, name)?.id.clone();
                    ctx.client()?.component(&canvas, &id)?
                }
                other => other?,
            };
            let c = &found.value;
            if a.has("--html") {
                let Some(frame) = &c.frame else {
                    return Err(Fail::Msg(format!("{} has no frame", c.name)));
                };
                let html = ctx.client()?.frame_source(frame, Some(&canvas))?;
                return ctx.print(&html);
            }
            if ctx.json {
                return ctx.json(&found.json);
            }
            ctx.print(&fmt_comp(c))
        }
        "new" | "set" => {
            let set = sub == "set";
            let a = parse("comp", rest, COMP_FLAGS, &[])?;
            let (canvas, which) = match (set, a.pos.as_slice()) {
                (false, [c]) => (c.clone(), None),
                (true, [c, n]) => (c.clone(), Some(n.clone())),
                _ => {
                    return Err(Fail::Usage(
                        "comp",
                        if set {
                            "comp set <canvas> <comp> [flags]".into()
                        } else {
                            "comp new <canvas> --name N [flags]".into()
                        },
                    ));
                }
            };
            let state = canvas_state(ctx, &canvas)?;
            let (id, name) = match &which {
                Some(w) => {
                    let c = find_comp(&state.value, w)?;
                    (
                        Some(c.id.clone()),
                        a.val("--name").unwrap_or(&c.name).to_string(),
                    )
                }
                None => {
                    let n = a
                        .val("--name")
                        .ok_or_else(|| Fail::Usage("comp", "--name is required".into()))?;
                    if find_comp(&state.value, n).is_ok() {
                        return Err(Fail::Msg(format!(
                            "a component is named {n} already; change it with `comp set`"
                        )));
                    }
                    (None, n.to_string())
                }
            };
            // An empty stdin (a script with nothing piped) keeps the source as it is.
            let source = stdin_text()?.filter(|s| !s.trim().is_empty());
            let opt = |k: &str| a.val(k).map(str::to_string);
            let op = Op::UpsertComponent {
                id,
                name: name.clone(),
                source,
                signature: opt("--signature"),
                description: opt("--description"),
                usage: opt("--usage"),
                frame: opt("--frame"),
            };
            let r = ctx.client()?.apply(&state.value.id, &[op])?;
            if ctx.json {
                return ctx.json(&r.json);
            }
            let cid = r
                .value
                .results
                .first()
                .and_then(|x| x.id.clone())
                .unwrap_or_default();
            ctx.print(&format!("{cid} {name} seq {}\n", r.value.seq))
        }
        _ => Err(Fail::Usage("comp", format!("no comp {sub}"))),
    }
}

/// `comp get`: the header line, the text fields that are set, then the source.
fn fmt_comp(c: &client::Component) -> String {
    let mut out = format!("{} {} · {} instances", c.id, c.name, c.instances);
    if let Some(f) = &c.frame {
        out.push_str(&format!(" · frame {f}"));
    }
    out.push('\n');
    for (label, v) in [
        ("signature", &c.signature),
        ("description", &c.description),
        ("usage", &c.usage),
    ] {
        if let Some(v) = v.as_deref().filter(|v| !v.trim().is_empty()) {
            out.push_str(&format!("{label}: {}\n", v.trim_end()));
        }
    }
    if !c.source.is_empty() {
        out.push_str("source:\n");
        out.push_str(c.source.trim_end());
        out.push('\n');
    }
    out
}

fn find_comp<'a>(state: &'a CanvasState, arg: &str) -> Res<&'a client::ComponentInfo> {
    state
        .components
        .iter()
        .find(|c| c.id == arg)
        .or_else(|| {
            state
                .components
                .iter()
                .find(|c| c.name.eq_ignore_ascii_case(arg))
        })
        .ok_or_else(|| {
            Fail::Msg(format!(
                "no component {arg}; `arakun canvas comp ls {}` lists them",
                state.id
            ))
        })
}

fn create<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    let a = parse("create", args, &["--id"], &[])?;
    let name = one_pos("create", &a, "name")?;
    let r = ctx.client()?.create_canvas(&name, a.val("--id"))?;
    if ctx.json {
        return ctx.json(&r.json);
    }
    let page = r.value.pages.first().map_or("", |p| p.id.as_str());
    ctx.print(&format!("{} {} page {page}\n", r.value.id, r.value.name))
}

/// A GitHub id: digits only. A login is not accepted, since nothing the canvas server can
/// reach resolves one.
fn github_id(cmd: &'static str, arg: &str) -> Res<String> {
    if !arg.is_empty() && arg.len() <= 20 && arg.bytes().all(|b| b.is_ascii_digit()) {
        return Ok(arg.to_string());
    }
    Err(Fail::Usage(
        cmd,
        format!("{arg} is not a GitHub id (digits); find one with `gh api users/{arg} --jq .id`"),
    ))
}

fn share<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    let a = parse("share", args, &["--role"], &[])?;
    let [canvas, account] = a.pos.as_slice() else {
        return Err(Fail::Usage(
            "share",
            "share <canvas> <github-id> --role R".into(),
        ));
    };
    let role = match a.val("--role") {
        Some(r @ ("editor" | "viewer")) => r,
        Some(_) => return Err(Fail::Usage("share", "--role is editor or viewer".into())),
        None => {
            return Err(Fail::Usage(
                "share",
                "--role editor|viewer is required".into(),
            ));
        }
    };
    let account = github_id("share", account)?;
    let id = canvas_id(ctx, canvas)?;
    let r = ctx.client()?.share(&id, &account, role)?;
    if ctx.json {
        return ctx.json(&r);
    }
    ctx.print(&format!("{account} {role}\n"))
}

fn unshare<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    let a = parse("unshare", args, &[], &[])?;
    let [canvas, account] = a.pos.as_slice() else {
        return Err(Fail::Usage(
            "unshare",
            "unshare <canvas> <github-id>".into(),
        ));
    };
    let account = github_id("unshare", account)?;
    let id = canvas_id(ctx, canvas)?;
    let r = ctx.client()?.unshare(&id, &account)?;
    if ctx.json {
        return ctx.json(&r);
    }
    let role = r.get("role").and_then(Value::as_str).unwrap_or("");
    ctx.print(&format!("{account} {role}\n"))
}

fn access<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    let a = parse("access", args, &[], &[])?;
    let canvas = one_pos("access", &a, "canvas")?;
    let id = canvas_id(ctx, &canvas)?;
    let r = ctx.client()?.access(&id)?;
    if ctx.json {
        return ctx.json(&r);
    }
    ctx.print(&fmt_access(&r))
}

fn fmt_access(v: &Value) -> String {
    let mut rows = vec![vec!["account".to_string(), "role".to_string()]];
    let mut list: Vec<(&str, &str)> = v
        .get("access")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|e| {
            (
                e.get("account").and_then(Value::as_str).unwrap_or(""),
                e.get("role").and_then(Value::as_str).unwrap_or(""),
            )
        })
        .collect();
    list.sort_by_key(|(_, role)| match *role {
        "owner" => 0,
        "editor" => 1,
        _ => 2,
    });
    rows.extend(list.into_iter().map(|(a, r)| vec![a.into(), r.into()]));
    table(&rows)
}

/// Where a new frame goes when no --at is given: right of the page's frames, level
/// with the topmost, 100 px apart.
fn next_spot(state: &CanvasState, page: &str) -> (f64, f64) {
    let frames: Vec<_> = state.frames.iter().filter(|f| f.page == page).collect();
    if frames.is_empty() {
        return (0., 0.);
    }
    let right = frames.iter().map(|f| f.x + f.w).fold(f64::MIN, f64::max);
    let top = frames.iter().map(|f| f.y).fold(f64::MAX, f64::min);
    ((right + 100.).round(), top)
}

/// The HTML for `new`: what was piped on stdin, or nothing with `--empty`, which
/// does not read stdin so an open but silent pipe cannot hang it.
fn new_html(empty: bool, stdin: impl FnOnce() -> Res<Option<String>>) -> Res<String> {
    if empty {
        return Ok(String::new());
    }
    stdin()?.filter(|s| !s.trim().is_empty()).ok_or_else(|| {
        Fail::Usage(
            "new",
            "no HTML on stdin: pipe it in (< frame.html), or pass --empty for a blank frame".into(),
        )
    })
}

fn new_frame<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    let a = parse(
        "new",
        args,
        &["--name", "--size", "--at", "--page"],
        &["--strict", "--empty"],
    )?;
    let canvas = one_pos("new", &a, "canvas")?;
    let name = a
        .val("--name")
        .ok_or_else(|| Fail::Usage("new", "--name is required".into()))?
        .to_string();
    let (w, h) =
        need_size("new", &a)?.ok_or_else(|| Fail::Usage("new", "--size is required".into()))?;
    let at = need_point("new", &a)?;
    let html = new_html(a.has("--empty"), stdin_text)?;
    let html = images::ready(ctx, &html, a.has("--strict"))?;
    let state = canvas_state(ctx, &canvas)?.value;
    let page = match a.val("--page") {
        Some(p) => find_page(&state, p)?.clone(),
        None => state
            .pages
            .first()
            .cloned()
            .ok_or_else(|| Fail::Msg(format!("{} has no pages", state.name)))?,
    };
    let (x, y) = at.unwrap_or_else(|| next_spot(&state, &page.id));
    let op = Op::CreateFrame {
        page: Some(page.id.clone()),
        name,
        x,
        y,
        w,
        h,
        html,
    };
    let r = ctx.client()?.apply(&state.id, &[op])?;
    if ctx.json {
        return ctx.json(&r.json);
    }
    let id = r
        .value
        .results
        .first()
        .and_then(|x| x.id.clone())
        .unwrap_or_default();
    ctx.print(&format!(
        "{id} page {} at {},{} {}x{} seq {}\n",
        page.id,
        num(x),
        num(y),
        num(w),
        num(h),
        r.value.seq
    ))
}

fn put<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    let a = parse("put", args, &["--canvas"], &["--strict"])?;
    let frame = one_pos("put", &a, "frame")?;
    let html = stdin_text()?
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| Fail::Usage("put", "pipe the HTML on stdin: put <frame> < f.html".into()))?;
    let html = images::ready(ctx, &html, a.has("--strict"))?;
    let canvas = frame_canvas(ctx, &frame, &a)?;
    let r = ctx
        .client()?
        .apply(&canvas, &[Op::SetHtml { frame, html }])?;
    applied(ctx, &r)
}

fn edit<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    let a = parse(
        "edit",
        args,
        &["--find", "--replace", "--canvas", "--base"],
        &["--strict"],
    )?;
    let frame = one_pos("edit", &a, "frame")?;
    let mut pairs = edit_pairs(&a).map_err(|e| Fail::Usage("edit", e))?;
    for (_, replace) in &mut pairs {
        *replace = images::ready(ctx, replace, a.has("--strict"))?;
    }
    let base = need_seq("edit", &a)?;
    let canvas = frame_canvas(ctx, &frame, &a)?;
    let op = Op::PatchHtml {
        frame: frame.clone(),
        edits: pairs.clone(),
    };
    let r = match ctx.client()?.submit(&canvas, &[op.to_json()], base) {
        Ok(r) => r,
        Err(e) => return Err(explain_edit(e, &frame, &pairs)),
    };
    if ctx.json {
        return ctx.json(&r.json);
    }
    let n = pairs.len();
    ctx.print(&format!(
        "ok {n} edit{} seq {}\n",
        if n == 1 { "" } else { "s" },
        r.value.seq
    ))
}

/// A failed patch_html, with the find that failed and what to do about it.
fn explain_edit(e: client::Error, frame: &str, pairs: &[(String, String)]) -> Fail {
    let client::Error::Op {
        code,
        edit: Some(i),
        ..
    } = &e
    else {
        return Fail::Client(e);
    };
    let Some((find, _)) = pairs.get(*i) else {
        return Fail::Client(e);
    };
    let hint = match code.as_str() {
        "no_match" => format!(
            "check the exact text with: arakun canvas cat {frame} | grep -nF '{}'",
            snippet(find).chars().take(30).collect::<String>()
        ),
        "ambiguous" => "make that find longer so it occurs once".into(),
        _ => String::new(),
    };
    Fail::Msg(format!(
        "nothing changed: --find #{} ({code}): \"{}\"; {hint}",
        i + 1,
        snippet(find)
    ))
}

fn apply<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    let a = parse("apply", args, &["--canvas", "--base"], &[])?;
    let file = one_pos("apply", &a, "file")?;
    let base = need_seq("apply", &a)?;
    let text = if file == "-" {
        stdin_text()?.unwrap_or_default()
    } else {
        std::fs::read_to_string(&file).map_err(|e| Fail::Msg(format!("{file}: {e}")))?
    };
    let ops = parse_ops(&text).map_err(|e| Fail::Msg(format!("{file}: {e}")))?;
    let canvas = match a.val("--canvas") {
        Some(c) => canvas_id(ctx, c)?,
        None => {
            let frame = ops
                .iter()
                .find_map(|o| o.get("frame").and_then(Value::as_str))
                .ok_or_else(|| {
                    Fail::Usage(
                        "apply",
                        "no op names a frame to find the canvas by; pass --canvas C".into(),
                    )
                })?
                .to_string();
            fetch_frame(ctx, &frame, None)?.value.canvas
        }
    };
    let r = ctx.client()?.submit(&canvas, &ops, base)?;
    if ctx.json {
        return ctx.json(&r.json);
    }
    ctx.print(&fmt_applied(&ops, &r.value))
}

fn mv<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    let a = parse("mv", args, &["--at", "--size", "--page", "--canvas"], &[])?;
    let frame = one_pos("mv", &a, "frame")?;
    let at = need_point("mv", &a)?;
    let wh = need_size("mv", &a)?;
    if at.is_none() && wh.is_none() && a.val("--page").is_none() {
        return Err(Fail::Usage("mv", "give --at, --size or --page".into()));
    }
    let canvas = frame_canvas(ctx, &frame, &a)?;
    let mut ops = Vec::new();
    if let Some(p) = a.val("--page") {
        let state = ctx.client()?.canvas(&canvas)?.value;
        let page = find_page(&state, p)?.id.clone();
        ops.push(Op::SetPage {
            frame: frame.clone(),
            page,
        });
    }
    if let Some((x, y)) = at {
        ops.push(Op::Move {
            frame: frame.clone(),
            x,
            y,
        });
    }
    if let Some((w, h)) = wh {
        ops.push(Op::Resize {
            frame: frame.clone(),
            w,
            h,
        });
    }
    let r = ctx.client()?.apply(&canvas, &ops)?;
    applied(ctx, &r)
}

fn rm<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    let a = parse("rm", args, &["--canvas"], &["--yes"])?;
    let frame = one_pos("rm", &a, "frame")?;
    let canvas = if a.has("--yes") {
        frame_canvas(ctx, &frame, &a)?
    } else {
        if !std::io::stdin().is_terminal() {
            return Err(Fail::Usage(
                "rm",
                "deleting needs --yes when stdin is not a terminal".into(),
            ));
        }
        let given = match a.val("--canvas") {
            Some(c) => Some(canvas_id(ctx, c)?),
            None => None,
        };
        let f = fetch_frame(ctx, &frame, given.as_deref())?.value;
        eprint!(
            "delete frame {} \"{}\" ({}x{}) from canvas {}? [y/N] ",
            f.info.id,
            f.info.name,
            num(f.info.w),
            num(f.info.h),
            f.canvas
        );
        let _ = std::io::stderr().flush();
        let mut line = String::new();
        let _ = std::io::stdin().read_line(&mut line);
        if !matches!(line.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
            return Err(Fail::Msg("not deleted".into()));
        }
        f.canvas
    };
    let r = ctx.client()?.apply(&canvas, &[Op::Delete { frame }])?;
    applied(ctx, &r)
}

/// Space between a frame and the one placed next to it.
const GAP: f64 = 100.;

/// How far copies of `sel` move when placed on `page` without --at or --offset: right of
/// every frame of that page level with them (any part of their height), `GAP` apart. On
/// another page with nothing level with them, they keep their place.
fn dup_offset(state: &CanvasState, sel: &[&client::FrameInfo], page: &str) -> (f64, f64) {
    let x0 = sel.iter().map(|f| f.x).fold(f64::MAX, f64::min);
    let y0 = sel.iter().map(|f| f.y).fold(f64::MAX, f64::min);
    let y1 = sel.iter().map(|f| f.y + f.h).fold(f64::MIN, f64::max);
    let right = state
        .frames
        .iter()
        .filter(|f| f.page == page && f.y < y1 && f.y + f.h > y0)
        .map(|f| f.x + f.w)
        .fold(f64::MIN, f64::max);
    if right == f64::MIN {
        return (0., 0.);
    }
    ((right + GAP - x0).round(), 0.)
}

fn dup<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    let a = parse(
        "dup",
        args,
        &["--at", "--offset", "--name", "--page", "--canvas"],
        &[],
    )?;
    if a.pos.is_empty() {
        return Err(Fail::Usage("dup", "which frames?".into()));
    }
    let at = need_point("dup", &a)?;
    let offset = a
        .val("--offset")
        .map(|s| {
            parse_point(s)
                .ok_or_else(|| Fail::Usage("dup", format!("--offset {s}: expected dx,dy")))
        })
        .transpose()?;
    if at.is_some() && offset.is_some() {
        return Err(Fail::Usage("dup", "--at or --offset, not both".into()));
    }
    if a.val("--name").is_some() && a.pos.len() > 1 {
        return Err(Fail::Usage(
            "dup",
            "--name names one copy: give one frame".into(),
        ));
    }
    let canvas = frame_canvas(ctx, &a.pos[0], &a)?;
    let state = ctx.client()?.canvas(&canvas)?.value;
    let mut sel = Vec::new();
    for id in &a.pos {
        let f = state.frames.iter().find(|f| f.id == *id).ok_or_else(|| {
            Fail::Msg(format!(
                "no frame {id} on {} ({}); frames copied together share a canvas",
                state.name, state.id
            ))
        })?;
        sel.push(f);
    }
    let page = match a.val("--page") {
        Some(p) => find_page(&state, p)?.id.clone(),
        None => sel[0].page.clone(),
    };
    let x0 = sel.iter().map(|f| f.x).fold(f64::MAX, f64::min);
    let y0 = sel.iter().map(|f| f.y).fold(f64::MAX, f64::min);
    let (dx, dy) = match (at, offset) {
        (Some((x, y)), _) => (x - x0, y - y0),
        (_, Some(d)) => d,
        _ => dup_offset(&state, &sel, &page),
    };
    let ids: Vec<String> = sel.iter().map(|f| f.id.clone()).collect();
    let sources = ctx.client()?.frame_sources(&state.id, &ids)?;
    let mut ops = Vec::new();
    let mut placed = Vec::new();
    for f in &sel {
        let source = sources
            .iter()
            .find(|s| s.id == f.id)
            .map(|s| s.source.clone())
            .ok_or_else(|| Fail::Msg(format!("could not read frame {}", f.id)))?;
        let name = a
            .val("--name")
            .map_or_else(|| format!("{} copy", f.name), str::to_string);
        let (x, y) = (f.x + dx, f.y + dy);
        placed.push((x, y, f.w, f.h, name.clone()));
        let page = Some(page.clone());
        ops.push(if f.kind == "scene" {
            Op::CreateSceneFrame {
                page,
                name,
                x,
                y,
                w: f.w,
                h: f.h,
                scene: source,
            }
        } else {
            Op::CreateFrame {
                page,
                name,
                x,
                y,
                w: f.w,
                h: f.h,
                html: source,
            }
        });
    }
    let r = ctx.client()?.apply(&state.id, &ops)?;
    if ctx.json {
        return ctx.json(&r.json);
    }
    let rows: Vec<Vec<String>> = placed
        .into_iter()
        .enumerate()
        .map(|(i, (x, y, w, h, name))| {
            vec![
                r.value
                    .results
                    .get(i)
                    .and_then(|x| x.id.clone())
                    .unwrap_or_default(),
                format!("{},{}", num(x), num(y)),
                format!("{}x{}", num(w), num(h)),
                name,
            ]
        })
        .collect();
    ctx.print(&table(&rows))
}

fn page<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    let Some((sub, rest)) = args.split_first() else {
        return Err(Fail::Usage("page", "new, rename or mv?".into()));
    };
    let a = parse("page", rest, &["--name", "--to"], &[])?;
    let to = a
        .val("--to")
        .map(|s| {
            s.parse::<usize>()
                .ok()
                .filter(|n| *n >= 1)
                .ok_or_else(|| Fail::Usage("page", format!("--to {s}: a position from 1")))
        })
        .transpose()?;
    match (sub.as_str(), a.pos.as_slice()) {
        ("new", [canvas]) => {
            let name = a
                .val("--name")
                .ok_or_else(|| Fail::Usage("page", "--name is required".into()))?
                .to_string();
            let id = canvas_id(ctx, canvas)?;
            let op = Op::CreatePage {
                name: name.clone(),
                index: to.map(|n| n - 1),
            };
            let r = ctx.client()?.apply(&id, &[op])?;
            if ctx.json {
                return ctx.json(&r.json);
            }
            let pid = r
                .value
                .results
                .first()
                .and_then(|x| x.id.clone())
                .unwrap_or_default();
            ctx.print(&format!("{pid} {name} seq {}\n", r.value.seq))
        }
        ("rename", [canvas, page]) => {
            let name = a
                .val("--name")
                .ok_or_else(|| Fail::Usage("page", "--name is required".into()))?
                .to_string();
            let state = canvas_state(ctx, canvas)?.value;
            let page = find_page(&state, page)?.id.clone();
            let r = ctx
                .client()?
                .apply(&state.id, &[Op::RenamePage { page, name }])?;
            applied(ctx, &r)
        }
        ("mv", [canvas, page]) => {
            let to = to.ok_or_else(|| Fail::Usage("page", "--to is required".into()))?;
            let state = canvas_state(ctx, canvas)?.value;
            let page = find_page(&state, page)?.id.clone();
            let order = reorder(&state.pages, &page, to - 1);
            let r = ctx
                .client()?
                .apply(&state.id, &[Op::ReorderPages { order }])?;
            applied(ctx, &r)
        }
        _ => Err(Fail::Usage("page", String::new())),
    }
}

/// The page ids with `page` moved to `index` (clamped to the end).
fn reorder(pages: &[PageRef], page: &str, index: usize) -> Vec<String> {
    let mut order: Vec<String> = pages
        .iter()
        .map(|p| p.id.clone())
        .filter(|id| id != page)
        .collect();
    order.insert(index.min(order.len()), page.to_string());
    order
}

/// The type the server stores a file under, by its extension.
fn content_type(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    Some(match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "svg" => "image/svg+xml",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "mp4" => "video/mp4",
        _ => return None,
    })
}

fn up<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    let a = parse("up", args, &["--canvas"], &[])?;
    if a.pos.is_empty() {
        return Err(Fail::Usage("up", "which files?".into()));
    }
    // Check every file before uploading any.
    let mut files = Vec::new();
    for p in &a.pos {
        let path = PathBuf::from(p);
        let kind = content_type(&path).ok_or_else(|| {
            Fail::Msg(format!(
                "{p}: unknown type; upload png, jpg, gif, webp, avif, svg, ico, woff2, woff, ttf, otf or mp4"
            ))
        })?;
        let data = std::fs::read(&path).map_err(|e| Fail::Msg(format!("{p}: {e}")))?;
        files.push((path, kind, data));
    }
    let mut rows = Vec::new();
    let mut answers = Vec::new();
    for (path, kind, data) in &files {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let r = ctx.client()?.upload(&name, kind, data)?;
        let mut label = name;
        if r.value.deduped {
            label.push_str(" (already there)");
        }
        rows.push(vec![r.value.url.clone(), size(r.value.bytes), label]);
        answers.push(r.json);
    }
    if ctx.json {
        return ctx.json(&json!({"assets": answers}));
    }
    ctx.print(&table(&rows))
}

// ── scene ───────────────────────────────────────────────────────────────────

fn scene<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    let Some((sub, rest)) = args.split_first() else {
        return Err(Fail::Usage("scene", "new, put, cat or shot?".into()));
    };
    match sub.as_str() {
        "new" => scene_new(ctx, rest),
        "put" => scene_put(ctx, rest),
        "cat" => scene_cat(ctx, rest),
        "shot" => scene_shot(ctx, rest),
        _ => Err(Fail::Usage("scene", format!("no scene {sub}"))),
    }
}

/// Runs the whole loop of `source` here, so a script that fails never reaches a frame.
fn check_scene(source: &str) -> Res {
    super::scene::Prepared::compile(source)
        .map(|_| ())
        .map_err(|e| Fail::Msg(format!("the scene does not run: {e}")))
}

fn scene_new<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    let a = parse("scene", args, &["--name", "--size", "--at", "--page"], &[])?;
    let canvas = one_pos("scene", &a, "canvas")?;
    let name = a
        .val("--name")
        .ok_or_else(|| Fail::Usage("scene", "--name is required".into()))?
        .to_string();
    let (w, h) =
        need_size("scene", &a)?.ok_or_else(|| Fail::Usage("scene", "--size is required".into()))?;
    let at = need_point("scene", &a)?;
    let source = stdin_text()?
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| super::scene::TEMPLATE.to_string());
    check_scene(&source)?;
    let state = canvas_state(ctx, &canvas)?.value;
    let page = match a.val("--page") {
        Some(p) => find_page(&state, p)?.clone(),
        None => state
            .pages
            .first()
            .cloned()
            .ok_or_else(|| Fail::Msg(format!("{} has no pages", state.name)))?,
    };
    let (x, y) = at.unwrap_or_else(|| next_spot(&state, &page.id));
    let op = Op::CreateSceneFrame {
        page: Some(page.id.clone()),
        name,
        x,
        y,
        w,
        h,
        scene: source,
    };
    let r = ctx.client()?.apply(&state.id, &[op])?;
    if ctx.json {
        return ctx.json(&r.json);
    }
    let id = r
        .value
        .results
        .first()
        .and_then(|x| x.id.clone())
        .unwrap_or_default();
    ctx.print(&format!(
        "{id} page {} at {},{} {}x{} seq {}\n",
        page.id,
        num(x),
        num(y),
        num(w),
        num(h),
        r.value.seq
    ))
}

fn scene_put<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    let a = parse("scene", args, &["--canvas"], &[])?;
    let frame = one_pos("scene", &a, "frame")?;
    let scene = stdin_text()?
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| {
            Fail::Usage(
                "scene",
                "pipe the script on stdin: scene put <frame> < scene.rhai".into(),
            )
        })?;
    check_scene(&scene)?;
    let canvas = frame_canvas(ctx, &frame, &a)?;
    let r = ctx
        .client()?
        .apply(&canvas, &[Op::SetScene { frame, scene }])?;
    applied(ctx, &r)
}

/// A scene frame with its script; an HTML frame is an error that says what to use.
fn scene_frame<W: std::io::Write>(
    ctx: &mut Ctx<W>,
    frame: &str,
    a: &Args,
) -> Res<client::Answer<client::Frame>> {
    let canvas = match a.val("--canvas") {
        Some(c) => Some(canvas_id(ctx, c)?),
        None => None,
    };
    let f = fetch_frame(ctx, frame, canvas.as_deref())?;
    if f.value.info.kind != "scene" {
        return Err(Fail::Msg(format!(
            "{frame} is an {} frame; `arakun canvas cat` and `shot` take it",
            f.value.info.kind
        )));
    }
    Ok(f)
}

fn scene_cat<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    let a = parse("scene", args, &["--canvas"], &[])?;
    let frame = one_pos("scene", &a, "frame")?;
    let f = scene_frame(ctx, &frame, &a)?;
    if ctx.json {
        return ctx.json(&f.json);
    }
    ctx.print(&f.value.source)
}

fn scene_shot<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    let a = parse(
        "scene",
        args,
        &["--t", "--scale", "--out", "--size", "--canvas"],
        &[],
    )?;
    let target = one_pos("scene", &a, "frame or .rhai file")?;
    let scale = shot_scale("scene", &a)?;
    let secs = match a.val("--t") {
        Some(t) => t
            .parse::<f32>()
            .ok()
            .filter(|t| t.is_finite())
            .ok_or_else(|| Fail::Usage("scene", format!("--t {t}: seconds into the loop")))?,
        None => 0.,
    };
    let local = Path::new(&target);
    let is_file = local.is_file()
        && local
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("rhai"));
    let (source, w, h, stem) = if is_file {
        let (w, h) = need_size("scene", &a)?.unwrap_or((800., 600.));
        let source =
            std::fs::read_to_string(local).map_err(|e| Fail::Msg(format!("{target}: {e}")))?;
        let stem = local
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "scene".into());
        (source, w, h, stem)
    } else {
        let f = scene_frame(ctx, &target, &a)?.value;
        (f.source, f.info.w, f.info.h, f.info.id)
    };
    let px = w * h * (scale as f64).powi(2);
    if px > MAX_SHOT_PX {
        return Err(Fail::Msg(format!(
            "{w}x{h} at scale {scale} is {:.0} Mpx; use a smaller --scale",
            px / 1e6
        )));
    }
    let out = match a.val("--out") {
        Some(o) => PathBuf::from(o),
        None => {
            let dir = std::env::temp_dir().join("arakun-canvas");
            std::fs::create_dir_all(&dir)
                .map_err(|e| Fail::Msg(format!("{}: {e}", dir.display())))?;
            dir.join(format!(
                "{stem}-t{}@{}x.png",
                num(secs as f64),
                num(scale as f64)
            ))
        }
    };
    let t0 = std::time::Instant::now();
    let pixmap =
        std::panic::catch_unwind(|| super::scene::shot(&source, w as f32, h as f32, scale, secs))
            .map_err(|_| Fail::Msg("the scene engine stopped on this script".into()))?
            .map_err(|e| Fail::Msg(format!("the scene does not run: {e}")))?;
    if let Some(dir) = out.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).map_err(|e| Fail::Msg(format!("{}: {e}", dir.display())))?;
    }
    pixmap
        .save_png(&out)
        .map_err(|e| Fail::Msg(format!("{}: {e}", out.display())))?;
    let bytes = std::fs::metadata(&out).map(|m| m.len()).unwrap_or(0);
    let (pw, ph) = (pixmap.width(), pixmap.height());
    if ctx.json {
        return ctx.json(&json!({
            "path": out.display().to_string(),
            "width": pw,
            "height": ph,
            "bytes": bytes,
            "t": secs,
            "ms": t0.elapsed().as_millis() as u64,
        }));
    }
    ctx.print(&format!("{} {pw}x{ph} {}\n", out.display(), size(bytes)))
}

/// `--scale` of a shot: a number from 0 to 8, 1 when not given.
fn shot_scale(cmd: &'static str, a: &Args) -> Res<f32> {
    match a.val("--scale") {
        Some(s) => s
            .parse::<f32>()
            .ok()
            .filter(|s| s.is_finite() && *s > 0. && *s <= 8.)
            .ok_or_else(|| Fail::Usage(cmd, format!("--scale {s}: a number from 0 to 8"))),
        None => Ok(1.),
    }
}

// ── shot ────────────────────────────────────────────────────────────────────

/// The largest render `shot` makes, in device pixels.
const MAX_SHOT_PX: f64 = 80e6;

fn shot<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    let a = parse(
        "shot",
        args,
        &[
            "--scale", "--out", "--size", "--canvas", "--el", "--pad", "--page",
        ],
        &[],
    )?;
    if a.val("--page").is_some() {
        let scale = if a.val("--scale").is_some() {
            shot_scale("shot", &a)?
        } else {
            sheet::SHEET_SCALE
        };
        return sheet::shot_page(ctx, &a, scale);
    }
    let target = one_pos("shot", &a, "frame or .html file")?;
    let scale = shot_scale("shot", &a)?;
    let el = a
        .val("--el")
        .map(|p| {
            super::query::parse_path(p).ok_or_else(|| {
                Fail::Usage("shot", format!("--el {p}: a path like 1.0.2, from find"))
            })
        })
        .transpose()?;
    let pad = match a.val("--pad") {
        Some(p) => p
            .parse::<f32>()
            .ok()
            .filter(|p| p.is_finite() && *p >= 0.)
            .ok_or_else(|| Fail::Usage("shot", format!("--pad {p}: px around the element")))?,
        None => 16.,
    };
    if a.val("--pad").is_some() && el.is_none() {
        return Err(Fail::Usage("shot", "--pad goes with --el".into()));
    }
    let local = Path::new(&target);
    let is_file = local.is_file()
        && local
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("html") || e.eq_ignore_ascii_case("htm"));
    let (html, w, h, stem) = if is_file {
        let (w, h) = need_size("shot", &a)?.unwrap_or((1440., 900.));
        let html =
            std::fs::read_to_string(local).map_err(|e| Fail::Msg(format!("{target}: {e}")))?;
        let stem = local
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "page".into());
        (html, w, h, stem)
    } else {
        let canvas = match a.val("--canvas") {
            Some(c) => Some(canvas_id(ctx, c)?),
            None => None,
        };
        let f = fetch_frame(ctx, &target, canvas.as_deref())?.value;
        if f.info.kind == "scene" {
            return Err(Fail::Msg(format!(
                "{target} is a scene frame; use `arakun canvas scene shot {target}`"
            )));
        }
        (f.source, f.info.w, f.info.h, f.info.id)
    };
    let (w, h) = (w.ceil() as u32, h.ceil() as u32);
    let px = w as f64 * h as f64 * (scale as f64).powi(2);
    if px > MAX_SHOT_PX {
        return Err(Fail::Msg(format!(
            "{w}x{h} at scale {scale} is {:.0} Mpx; use a smaller --scale",
            px / 1e6
        )));
    }
    let out = match a.val("--out") {
        Some(o) => PathBuf::from(o),
        None => {
            let dir = std::env::temp_dir().join("arakun-canvas");
            std::fs::create_dir_all(&dir)
                .map_err(|e| Fail::Msg(format!("{}: {e}", dir.display())))?;
            let part = el
                .as_ref()
                .map(|p| format!("-{}", super::query::fmt_path(p)))
                .unwrap_or_default();
            dir.join(format!("{stem}{part}@{}x.png", num(scale as f64)))
        }
    };
    // Relative asset paths (`/assets/<hash>.png`) load from the server, as in the app.
    // Read after the fetch: it may have moved to the server's former name.
    let base = format!("{}/", client::base_url());
    let t0 = std::time::Instant::now();
    let (pw, ph, bytes) = match &el {
        Some(path) => render_element_png(&html, w, h, scale, &base, path, pad, &out),
        None => render_png(&html, w, h, scale, &base, &out),
    }
    .map_err(Fail::Msg)?;
    if ctx.json {
        return ctx.json(&json!({
            "path": out.display().to_string(),
            "width": pw,
            "height": ph,
            "bytes": bytes,
            "ms": t0.elapsed().as_millis() as u64,
        }));
    }
    ctx.print(&format!("{} {pw}x{ph} {}\n", out.display(), size(bytes)))
}

/// Renders the part of `html` (in a `w`×`h` viewport at `scale`) around the border box
/// of the element at `path`, `pad` CSS px out on each side and inside the frame, and
/// writes a PNG; (width, height, bytes) of the file. Only that part is painted.
#[allow(clippy::too_many_arguments)]
fn render_element_png(
    html: &str,
    w: u32,
    h: u32,
    scale: f32,
    base: &str,
    path: &[u32],
    pad: f32,
    out: &Path,
) -> Result<(u32, u32, u64), String> {
    let opts = lienzo::embed::Options {
        base_url: Some(base.to_string()),
        scale,
        ..lienzo::embed::Options::default()
    };
    let rendered = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut page = lienzo::embed::Page::new(html, &opts);
        let rec = page.record(w, h, 0., scale);
        let n = page.node_at_path(path).ok_or_else(|| {
            format!(
                "no element at {}; `arakun canvas find` prints paths",
                super::query::fmt_path(path)
            )
        })?;
        let [x, y, bw, bh] = page
            .boxes(n)
            .ok_or("the element draws nothing (display: none)")?
            .border
            .bounds();
        let (s, (pw, ph)) = (rec.scale(), rec.size());
        let x0 = ((x - pad) * s).floor().clamp(0., pw as f32) as u32;
        let y0 = ((y - pad) * s).floor().clamp(0., ph as f32) as u32;
        let x1 = ((x + bw + pad) * s).ceil().clamp(0., pw as f32) as u32;
        let y1 = ((y + bh + pad) * s).ceil().clamp(0., ph as f32) as u32;
        if x1 <= x0 || y1 <= y0 {
            return Err("the element is outside the frame".to_string());
        }
        Ok(rec.render_region([x0, y0, x1 - x0, y1 - y0]))
    }))
    .map_err(|_| "lienzo could not render this frame (it panicked)".to_string())??;
    if let Some(dir) = out.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    image::save_buffer_with_format(
        out,
        &rendered.rgba(),
        rendered.width,
        rendered.height,
        image::ColorType::Rgba8,
        image::ImageFormat::Png,
    )
    .map_err(|e| format!("{}: {e}", out.display()))?;
    let bytes = std::fs::metadata(out).map(|m| m.len()).unwrap_or(0);
    Ok((rendered.width, rendered.height, bytes))
}

/// Renders `html` in a `w`×`h` viewport at `scale` and writes a PNG; (width, height,
/// bytes) of the file.
fn render_png(
    html: &str,
    w: u32,
    h: u32,
    scale: f32,
    base: &str,
    out: &Path,
) -> Result<(u32, u32, u64), String> {
    let opts = lienzo::embed::Options {
        base_url: Some(base.to_string()),
        scale,
        ..lienzo::embed::Options::default()
    };
    // lienzo is young: a page it chokes on must end in an error, not a crash.
    let rendered = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        lienzo::embed::render_html(html, w, h, &opts)
    }))
    .map_err(|_| "lienzo could not render this frame (it panicked)".to_string())?;
    if let Some(dir) = out.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    image::save_buffer_with_format(
        out,
        &rendered.rgba(),
        rendered.width,
        rendered.height,
        image::ColorType::Rgba8,
        image::ImageFormat::Png,
    )
    .map_err(|e| format!("{}: {e}", out.display()))?;
    let bytes = std::fs::metadata(out).map(|m| m.len()).unwrap_or(0);
    Ok((rendered.width, rendered.height, bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    fn state() -> CanvasState {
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
    fn share_takes_a_github_id_and_lists_owners_first() {
        assert_eq!(github_id("share", "65110807").unwrap(), "65110807");
        assert!(matches!(
            github_id("share", "dani"),
            Err(Fail::Usage("share", _))
        ));
        assert!(matches!(
            github_id("share", ""),
            Err(Fail::Usage("share", _))
        ));
        assert!(handles(&s(&["share", "cv", "1", "--role", "viewer"])));
        assert!(command_help("share").is_some() && command_help("unshare").is_some());
        let out = fmt_access(&json!({"access": [
            {"account": "777", "role": "viewer"},
            {"account": "1", "role": "owner"},
        ]}));
        assert!(out.find("owner").unwrap() < out.find("viewer").unwrap());
    }

    #[test]
    fn handles_its_commands_and_leaves_sources_to_the_tab() {
        assert!(handles(&[]));
        assert!(handles(&s(&["--help"])));
        assert!(handles(&s(&["ls"])));
        assert!(handles(&s(&["edit", "f1"])));
        assert!(!handles(&s(&["--stats"])));
        assert!(!handles(&s(&["./canvas.json"])));
        assert!(!handles(&s(&["https://doop.arakun.dev/c/x"])));
    }

    #[test]
    fn new_refuses_an_empty_stdin_unless_empty_is_asked_for() {
        for stdin in [None, Some(""), Some(" \n\t")] {
            match new_html(false, || Ok(stdin.map(str::to_string))) {
                Err(Fail::Usage("new", why)) => assert!(why.contains("--empty"), "{why}"),
                other => panic!("{stdin:?}: {other:?}"),
            }
        }
        assert_eq!(
            new_html(false, || Ok(Some("<h1>Hi</h1>".into()))).unwrap(),
            "<h1>Hi</h1>"
        );
        let html = new_html(true, || panic!("--empty must not read stdin")).unwrap();
        assert_eq!(html, "");
    }

    #[test]
    fn parses_flags_values_and_aliases() {
        let a = parse(
            "new",
            &s(&[
                "cv",
                "--name",
                "Hero",
                "-s",
                "1440x900",
                "--at=-10,20",
                "--page",
                "2",
            ]),
            &["--name", "--size", "--at", "--page"],
            &[],
        )
        .unwrap();
        assert_eq!(a.pos, s(&["cv"]));
        assert_eq!(a.val("--size"), Some("1440x900"));
        assert_eq!(a.val("--at"), Some("-10,20"));
        assert_eq!(a.val("--page"), Some("2"));
        assert!(matches!(
            parse("new", &s(&["--bogus"]), &["--name"], &[]),
            Err(Fail::Usage("new", _))
        ));
        assert!(matches!(
            parse("new", &s(&["--name"]), &["--name"], &[]),
            Err(Fail::Usage("new", _))
        ));
        let a = parse("rm", &s(&["f", "-y"]), &[], &["--yes"]).unwrap();
        assert!(a.has("--yes"));
        // A negative number is a value, and `--` ends the flags.
        let a = parse("x", &s(&["--", "--find"]), &[], &[]).unwrap();
        assert_eq!(a.pos, s(&["--find"]));
    }

    #[test]
    fn parses_sizes_and_points() {
        assert_eq!(parse_size("1440x900"), Some((1440., 900.)));
        assert_eq!(parse_size("390×844"), Some((390., 844.)));
        assert_eq!(parse_size("0x10"), None);
        assert_eq!(parse_size("10"), None);
        assert_eq!(parse_point("-40,12.5"), Some((-40., 12.5)));
        assert_eq!(parse_point("1;2"), None);
    }

    #[test]
    fn pairs_finds_with_replaces_in_order() {
        let a = parse(
            "edit",
            &s(&[
                "f",
                "--find",
                "a",
                "--replace",
                "",
                "--find",
                "c",
                "--replace",
                "d",
            ]),
            &["--find", "--replace"],
            &[],
        )
        .unwrap();
        assert_eq!(
            edit_pairs(&a).unwrap(),
            vec![("a".into(), "".into()), ("c".into(), "d".into())]
        );
        let bad = |v: &[&str]| {
            let a = parse("edit", &s(v), &["--find", "--replace"], &[]).unwrap();
            edit_pairs(&a).unwrap_err()
        };
        assert!(bad(&["--find", "a"]).contains("no --replace"));
        assert!(bad(&["--replace", "a"]).contains("without a --find"));
        assert!(bad(&["--find", "a", "--find", "b"]).contains("needs a --replace"));
        assert!(bad(&[]).contains("at least one"));
    }

    #[test]
    fn reads_ops_from_jsonl_or_an_array() {
        let ops = parse_ops("# make it\n{\"op\":\"move\",\"frame\":\"f\",\"x\":1,\"y\":2}\n\n// and\n{\"op\":\"delete\",\"frame\":\"g\"}\n").unwrap();
        assert_eq!(ops.len(), 2);
        assert_eq!(
            parse_ops("[{\"op\":\"delete\",\"frame\":\"g\"}]")
                .unwrap()
                .len(),
            1
        );
        assert!(parse_ops("{\"op\":1}").unwrap_err().contains("no \"op\""));
        assert!(parse_ops("{nope").unwrap_err().starts_with("line 1"));
        assert!(parse_ops("\n").unwrap_err().contains("no ops"));
    }

    #[test]
    fn formats_canvases_as_a_table() {
        let list: Vec<CanvasSummary> = serde_json::from_value(json!([
            {"id": "Ab3dEf9hJk", "name": "Demo App", "frames": 120, "pages": 12, "bytes": 12582912, "seq": 16, "role": "owner"},
            {"id": "x", "name": "Tiny", "frames": 0, "pages": 1, "bytes": 0, "seq": 0, "role": "editor"}
        ]))
        .unwrap();
        assert_eq!(
            fmt_ls(&list),
            "id          frames  pages  size   role    name\n\
             Ab3dEf9hJk  120     12     12.0M  owner   Demo App\n\
             x           0       1      1k     editor  Tiny\n"
        );
    }

    #[test]
    fn shows_frames_grouped_by_page() {
        let out = fmt_show(&state(), None);
        assert_eq!(
            out,
            "Demo App (cv1) seq 16 · 2 pages · 3 frames\n\
             id   x,y         wxh       kb    name\n\
             # page p1 \"Page 1\" · 2 frames\n\
             f1   0,0         1440x900  102k  Home\n\
             f22  1540,-20.5  390x844   1k    Settings [locked]\n\
             # page p2 \"Onboarding\" · 1 frame\n\
             f3   0,0         800x600   3k    Intro [scene]\n"
        );
        let one = fmt_show(&state(), Some("p2"));
        assert!(one.contains("Intro") && !one.contains("Home"));
    }

    #[test]
    fn finds_pages_canvases_and_components() {
        let st = state();
        assert_eq!(find_page(&st, "p2").unwrap().id, "p2");
        assert_eq!(find_page(&st, "onboarding").unwrap().id, "p2");
        assert_eq!(find_page(&st, "1").unwrap().id, "p1");
        assert!(find_page(&st, "3").is_err());
        assert_eq!(find_comp(&st, "agentcard").unwrap().id, "c1");
        let list: Vec<CanvasSummary> = serde_json::from_value(json!([
            {"id": "a", "name": "Same"}, {"id": "b", "name": "same"}, {"id": "c", "name": "Other"}
        ]))
        .unwrap();
        assert_eq!(find_canvas(&list, "b").unwrap().id, "b");
        assert_eq!(find_canvas(&list, "OTHER").unwrap().id, "c");
        assert!(
            matches!(find_canvas(&list, "same"), Err(Fail::Msg(m)) if m.contains("2 canvases"))
        );
        assert!(find_canvas(&list, "nope").is_err());
    }

    #[test]
    fn formats_a_component_with_its_source() {
        let c: client::Component = serde_json::from_value(json!({
            "id": "c1", "name": "Card", "source": "<div>{{title}}</div>\n",
            "signature": "Card(title)", "description": "A card", "usage": "  ",
            "frame": "f9", "instances": 3
        }))
        .unwrap();
        assert_eq!(
            fmt_comp(&c),
            "c1 Card · 3 instances · frame f9\nsignature: Card(title)\ndescription: A card\nsource:\n<div>{{title}}</div>\n"
        );
    }

    #[test]
    fn formats_pages_tokens_and_css() {
        let st = state();
        assert_eq!(
            fmt_pages(&st),
            "#  id  frames  name\n1  p1  2       Page 1\n2  p2  1       Onboarding\n"
        );
        assert_eq!(
            fmt_tokens(&st.tokens, &st.themes, None),
            "themes: light night\n--bg  color   #000\n--r   radius  4px\n"
        );
        assert!(fmt_tokens(&st.tokens, &st.themes, Some("light")).contains("--bg  color   #fff"));
        assert_eq!(
            tokens_css(&st.tokens, &st.themes),
            ":root{--bg:#000;--r:4px}\n:root[data-doop-theme=\"light\"],[data-doop-theme=\"light\"]{--bg:#fff}\n"
        );
    }

    #[test]
    fn places_a_new_frame_right_of_the_page() {
        let st = state();
        assert_eq!(next_spot(&st, "p1"), (2030., -20.5));
        assert_eq!(next_spot(&st, "empty"), (0., 0.));
    }

    #[test]
    fn places_copies_right_of_the_frames_level_with_them() {
        let st = state();
        let f1 = st.frames.iter().find(|f| f.id == "f1").unwrap();
        let f22 = st.frames.iter().find(|f| f.id == "f22").unwrap();
        // f22 is level with f1 and ends at 1930: the copy starts 100 px after it
        assert_eq!(dup_offset(&st, &[f1], "p1"), (2030., 0.));
        // both together keep their layout and move as one
        assert_eq!(dup_offset(&st, &[f1, f22], "p1"), (2030., 0.));
        // onto a page with nothing level with them: they keep their place
        assert_eq!(dup_offset(&st, &[f1], "empty"), (0., 0.));
        // p2's scene frame is level with f1: right of it
        assert_eq!(dup_offset(&st, &[f1], "p2"), (900., 0.));
    }

    #[test]
    fn dup_checks_its_flags_before_asking_the_server() {
        let mut ctx = Ctx {
            json: false,
            client: None,
            out: Vec::new(),
        };
        let usage = |ctx: &mut Ctx<Vec<u8>>, v: &[&str]| {
            matches!(dispatch(ctx, &s(v)), Err(Fail::Usage("dup", _)))
        };
        assert!(usage(&mut ctx, &["dup"]));
        assert!(usage(
            &mut ctx,
            &["dup", "f1", "--at", "1,2", "--offset", "3,4"]
        ));
        assert!(usage(&mut ctx, &["dup", "f1", "f2", "--name", "X"]));
        assert!(usage(&mut ctx, &["dup", "f1", "--offset", "3"]));
        assert!(ctx.client.is_none());
    }

    #[test]
    fn reorders_pages_to_a_position() {
        let st = state();
        assert_eq!(reorder(&st.pages, "p2", 0), s(&["p2", "p1"]));
        assert_eq!(reorder(&st.pages, "p1", 9), s(&["p2", "p1"]));
    }

    #[test]
    fn formats_an_applied_batch() {
        let ops = vec![
            json!({"op": "create_frame"}),
            json!({"op": "move", "frame": "f1"}),
        ];
        let applied: Applied = serde_json::from_value(
            json!({"seq": 9, "results": [{"seq": 8, "id": "nf"}, {"seq": 9, "id": "f1"}]}),
        )
        .unwrap();
        assert_eq!(
            fmt_applied(&ops, &applied),
            "0  create_frame  nf\n1  move          f1\nok seq 9\n"
        );
    }

    #[test]
    fn explains_a_find_that_did_not_match() {
        let e = client::Error::Op {
            index: Some(0),
            op: Some("patch_html".into()),
            code: "no_match".into(),
            message: "edit 1: find text not found".into(),
            edit: Some(1),
        };
        let pairs = vec![
            ("a".to_string(), "b".to_string()),
            ("<h1>Old title</h1>".to_string(), "x".to_string()),
        ];
        let Fail::Msg(m) = explain_edit(e, "f1", &pairs) else {
            panic!("a message");
        };
        assert!(
            m.contains("--find #2") && m.contains("<h1>Old title</h1>"),
            "{m}"
        );
        assert!(m.contains("arakun canvas cat f1 | grep -nF"), "{m}");
    }

    #[test]
    fn guide_topics_stay_short() {
        let default = guide_text(None).unwrap();
        assert!(default.contains("Workflow") && default.contains("no JavaScript"));
        for t in ["html", "edit", "ops", "comp", "assets", "scene"] {
            assert!(guide_text(Some(t)).is_some(), "{t}");
        }
        assert!(guide_text(Some("nope")).is_none());
        // About 4 bytes a token: the whole guide stays under ~1.6k tokens.
        assert!(guide_text(Some("all")).unwrap().len() < 6200);
    }

    #[test]
    fn every_op_in_the_guide_is_json() {
        for (at, _) in GUIDE.match_indices("{\"op\"") {
            let mut one = serde_json::Deserializer::from_str(&GUIDE[at..]).into_iter::<Value>();
            assert!(
                matches!(one.next(), Some(Ok(_))),
                "{}",
                GUIDE[at..].lines().next().unwrap_or_default()
            );
        }
    }

    #[test]
    fn every_command_has_help() {
        for c in COMMANDS {
            assert!(command_help(c).is_some(), "{c}");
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
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/canvas/cli/help.snap");
        if crate::env_flag::on("ARAKUN_BLESS") {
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
            out: Vec::new(),
        };
        dispatch(&mut ctx, &s(&["edit", "--help"])).unwrap();
        dispatch(&mut ctx, &s(&["guide", "ops"])).unwrap();
        let out = String::from_utf8(ctx.out).unwrap();
        assert!(out.starts_with("arakun canvas edit <frame>"));
        assert!(out.contains("patch_html"));
        assert!(ctx.client.is_none());
    }

    #[test]
    fn shot_renders_a_local_file() {
        let dir = std::env::temp_dir().join(format!("arakun-canvas-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let html = dir.join("p.html");
        std::fs::write(&html, "<body style='margin:0;background:#123456'><p>Hi</p>").unwrap();
        let out = dir.join("p.png");
        let mut ctx = Ctx {
            json: false,
            client: None,
            out: Vec::new(),
        };
        let args = s(&[
            html.to_str().unwrap(),
            "--size",
            "200x100",
            "--scale",
            "2",
            "-o",
            out.to_str().unwrap(),
        ]);
        shot(&mut ctx, &args).unwrap();
        let printed = String::from_utf8(ctx.out).unwrap();
        assert!(printed.contains(" 400x200 "), "{printed}");
        let img = image::open(&out).unwrap().to_rgba8();
        assert_eq!(img.dimensions(), (400, 200));
        assert_eq!(img.get_pixel(390, 190).0, [0x12, 0x34, 0x56, 0xff]);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A server that gives each connection the next answer, for commands that call it.
    fn serve(answers: Vec<String>) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for body in answers {
                let Ok((mut stream, _)) = listener.accept() else {
                    return;
                };
                let mut buf = [0u8; 8192];
                let mut req = Vec::new();
                while !req.windows(4).any(|w| w == b"\r\n\r\n") {
                    match stream.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => req.extend_from_slice(&buf[..n]),
                    }
                }
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        url
    }

    #[test]
    fn shot_page_tiles_the_frames_into_one_labeled_sheet() {
        let dir = std::env::temp_dir().join(format!("arakun-canvas-sheet-{}", std::process::id()));
        let out = dir.join("sheet.png");
        let url = serve(vec![
            r#"{"canvases":[{"id":"cv1","name":"Demo","frames":3,"pages":2,"bytes":1,"seq":1,"role":"owner"}]}"#.into(),
            json!({
                "id": "cv1", "name": "Demo", "seq": 3,
                "pages": [{"id": "p1", "name": "Home page"}, {"id": "p2", "name": "Other"}],
                "frames": [
                    {"id": "b2", "page": "p1", "name": "Phone <1>", "kind": "html", "x": 300, "y": 0, "w": 100, "h": 200, "z": 1, "locked": false, "bytes": 1, "rev": 1},
                    {"id": "a1", "page": "p1", "name": "Desktop", "kind": "html", "x": 0, "y": 0, "w": 400, "h": 200, "z": 0, "locked": false, "bytes": 1, "rev": 1},
                    {"id": "s3", "page": "p1", "name": "Anim", "kind": "scene", "x": 0, "y": 300, "w": 100, "h": 100, "z": 2, "locked": false, "bytes": 1, "rev": 1},
                    {"id": "o4", "page": "p2", "name": "Elsewhere", "kind": "html", "x": 0, "y": 0, "w": 100, "h": 100, "z": 0, "locked": false, "bytes": 1, "rev": 1}
                ],
                "components": [], "tokens": [], "themes": []
            })
            .to_string(),
            json!({"frames": [
                {"id": "a1", "rev": 1, "source": "<body style='margin:0;background:#ff0000'>"},
                {"id": "b2", "rev": 1, "source": "<body style='margin:0;background:#0000ff'>"}
            ]})
            .to_string(),
        ]);
        let mut ctx = Ctx {
            json: false,
            client: Some(Client::new(&url, "test-session".into())),
            out: Vec::new(),
        };
        let args = s(&[
            "--page",
            "home PAGE",
            "--canvas",
            "demo",
            "-o",
            out.to_str().unwrap(),
        ]);
        shot(&mut ctx, &args).unwrap();
        let printed = String::from_utf8(ctx.out).unwrap();
        let lines: Vec<_> = printed.lines().collect();
        // top to bottom, left to right; the scene and the other page's frame are left out
        assert_eq!(&lines[1..], ["a1 Desktop", "b2 Phone <1>"], "{printed}");
        let img = image::open(&out).unwrap().to_rgba8();
        assert!(lines[0].starts_with(&out.display().to_string()));
        assert!(lines[0].contains(&format!(" {}x{} ", img.width(), img.height())));
        // at 0.5: a 200x100 tile and a 50x100 one, plus margins and label strips
        assert!(
            img.width() < 400 && img.height() < 300,
            "{:?}",
            img.dimensions()
        );
        let has = |c: [u8; 4]| img.pixels().any(|p| p.0 == c);
        assert!(has([0xff, 0, 0, 0xff]), "the desktop tile is red");
        assert!(has([0, 0, 0xff, 0xff]), "the phone tile is blue");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn shot_page_needs_a_canvas_and_no_frame() {
        let run = |args: &[&str]| {
            let mut ctx = Ctx {
                json: false,
                client: None,
                out: Vec::new(),
            };
            shot(&mut ctx, &s(args))
        };
        assert!(matches!(
            run(&["--page", "1"]),
            Err(Fail::Usage("shot", m)) if m.contains("--canvas")
        ));
        assert!(matches!(
            run(&["f1", "--page", "1", "--canvas", "c"]),
            Err(Fail::Usage("shot", _))
        ));
        assert!(matches!(
            run(&["--page", "1", "--canvas", "c", "--el", "1.0"]),
            Err(Fail::Usage("shot", _))
        ));
        assert!(matches!(
            run(&["--page", "1", "--canvas", "c", "--scale", "9"]),
            Err(Fail::Usage("shot", _))
        ));
    }

    #[test]
    fn shot_help_describes_the_page_sheet() {
        let help = command_help("shot").unwrap();
        assert!(help.contains("--page P --canvas C"));
        assert!(HELP.contains("shot --page P --canvas C"));
    }

    #[test]
    fn shot_crops_to_an_element() {
        let dir = std::env::temp_dir().join(format!("arakun-canvas-el-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let html = dir.join("p.html");
        std::fs::write(
            &html,
            "<body style='margin:0;background:#fff'>\
             <div style='position:absolute;left:50px;top:20px;width:40px;height:30px;background:#f00'></div>\
             <div style='position:absolute;left:0;top:90px;width:10px;height:10px;background:#00f'></div>",
        )
        .unwrap();
        let out = dir.join("el.png");
        let run = |args: &[&str]| {
            let mut ctx = Ctx {
                json: false,
                client: None,
                out: Vec::new(),
            };
            shot(&mut ctx, &s(args)).map(|_| String::from_utf8(ctx.out).unwrap())
        };
        let (h, o) = (html.to_str().unwrap(), out.to_str().unwrap());
        let printed = run(&[
            h, "--size", "200x100", "--scale", "2", "--el", "1.0", "--pad", "5", "-o", o,
        ])
        .unwrap();
        // (40 + 2·5) × (30 + 2·5) at 2x
        assert!(printed.contains(" 100x80 "), "{printed}");
        let img = image::open(&out).unwrap().to_rgba8();
        assert_eq!(img.get_pixel(50, 40).0, [0xff, 0, 0, 0xff]);
        assert_eq!(img.get_pixel(2, 2).0, [0xff, 0xff, 0xff, 0xff]);
        // the pad stops at the frame's edge
        let printed = run(&[h, "--size", "200x100", "--el", "1.1", "-o", o]).unwrap();
        assert!(printed.contains(" 26x26 "), "{printed}");
        assert!(
            matches!(run(&[h, "--el", "1.9", "-o", o]), Err(Fail::Msg(m)) if m.contains("no element"))
        );
        assert!(matches!(
            run(&[h, "--el", "x"]),
            Err(Fail::Usage("shot", _))
        ));
        assert!(matches!(
            run(&[h, "--pad", "4"]),
            Err(Fail::Usage("shot", _))
        ));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn scene_shot_draws_a_local_script_without_a_session() {
        let dir =
            std::env::temp_dir().join(format!("arakun-scene-shot-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let rhai = dir.join("s.rhai");
        std::fs::write(&rhai, crate::canvas::scene::TEMPLATE).unwrap();
        let out = dir.join("s.png");
        let mut ctx = Ctx {
            json: false,
            client: None,
            out: Vec::new(),
        };
        let args = s(&[
            "shot",
            rhai.to_str().unwrap(),
            "--size",
            "300x200",
            "--t",
            "1.5",
            "--scale",
            "2",
            "-o",
            out.to_str().unwrap(),
        ]);
        scene(&mut ctx, &args).unwrap();
        let printed = String::from_utf8(ctx.out).unwrap();
        assert!(printed.contains(" 600x400 "), "{printed}");
        assert_eq!(
            image::open(&out).unwrap().to_rgba8().dimensions(),
            (600, 400)
        );
        assert!(ctx.client.is_none());
        // a broken script is an error that names the line, not a crash
        std::fs::write(&rhai, "let n = [];\nn.push(slab(1));\nn").unwrap();
        let mut ctx = Ctx {
            json: false,
            client: None,
            out: Vec::new(),
        };
        let e = scene(&mut ctx, &s(&["shot", rhai.to_str().unwrap()])).unwrap_err();
        assert!(matches!(&e, Fail::Msg(m) if m.contains("line 2")), "{e:?}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn scene_needs_a_subcommand_and_checks_scripts() {
        let mut ctx = Ctx {
            json: false,
            client: None,
            out: Vec::new(),
        };
        assert!(matches!(
            scene(&mut ctx, &s(&[])),
            Err(Fail::Usage("scene", _))
        ));
        assert!(matches!(
            scene(&mut ctx, &s(&["play", "f1"])),
            Err(Fail::Usage("scene", _))
        ));
        assert!(check_scene(crate::canvas::scene::TEMPLATE).is_ok());
        assert!(check_scene("[]").is_err());
    }

    /// Against the real backend, with the app's session: ARAKUN_CANVAS_E2E=<canvas name>
    /// (made when missing; the backend has no route to delete a canvas, so reuse one).
    /// Adds a frame, edits, reads and shoots it, then deletes it.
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
        run_cmd(&["rm", &frame, "--canvas", &canvas, "--yes"]);
        let _ = std::fs::remove_file(ops);
    }
}
