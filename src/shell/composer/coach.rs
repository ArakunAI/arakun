//! Where a session's context goes, from the composer's "N% context": a
//! dialog with two views. Overview: three numbers, the window as a grid of
//! squares and the fixes worth the most per message. Every message: what
//! rides along with each message as blocks by size, with an inspector for
//! the one picked. Each fix asks to confirm, runs off the main thread and can
//! be undone. Claude Code sessions only, as only their transcripts are read
//! (`usage_where::session_report`).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{BorderStyle, PathBuilder};

use super::*;
use crate::agent::context_fix::{self, Fix, FixRecord, Reach, SkillScope};
use crate::t;
use crate::ui::Type;
use crate::usage_where::{Kind, SessionReport, count};

/// Past this share of the window the context gets the attention color and
/// a new session is offered: each message sends all of it again.
const ATTENTION_PERCENT: u64 = 50;
/// Past this many tokens in context, attention fires even on a 1M window
/// (50% of 1M is 500k, well after cache reads and misses start hurting).
const ATTENTION_TOKENS: u64 = 200_000;

/// The dialog's size on a roomy window; it never outgrows a short one.
const WIDTH: f32 = 780.;
const MAX_HEIGHT: f32 = 552.;
/// Below this panel width the two columns stack and the body scrolls.
const TWO_COLUMNS_FROM: f32 = 720.;

/// The window grid: 20 by 10 squares, each a 200th of the window.
const GRID_COLS: usize = 20;
const GRID_ROWS: usize = 10;
const CELL: f32 = 12.;
/// The gap between squares and between blocks: enough to tell pastel
/// neighbours apart without leaning on their color.
const GAP: f32 = 2.;

/// Fix cards the Overview shows; one fewer when one is open to confirm.
const FIX_CARDS: usize = 4;
/// Blocks the Every message view draws before it folds the rest into one.
const BLOCKS: usize = 6;
/// What the Every message view takes besides its treemap: the header,
/// the tabs, the line above it, the footer and the gaps.
const AROUND_TREEMAP: f32 = 200.;
const TREEMAP_MIN_H: f32 = 160.;
const INSPECTOR_W: f32 = 260.;

pub(in crate::shell) fn needs_attention(percent: u64, used: Option<u64>) -> bool {
    percent > ATTENTION_PERCENT || used.is_some_and(|u| u >= ATTENTION_TOKENS)
}

/// Only Claude Code's transcripts are read, and only on this computer.
pub(in crate::shell) fn has_detail(agent: AgentKind, remote: bool, session: Option<&str>) -> bool {
    agent == AgentKind::Claude && !remote && session.is_some()
}

/// What was read for one session: its report, if its transcript is here,
/// and the fixes applied and not undone.
#[derive(Clone)]
struct Read {
    report: Option<Arc<SessionReport>>,
    applied: Vec<FixRecord>,
    /// Reading it failed, so the dialog stops saying it is reading.
    failed: bool,
    /// The main checkout of the session's repository, or its folder outside
    /// one: where its server fixes apply, for the whole project.
    root: Option<PathBuf>,
    /// When it was last changed, on `Coach::clock`: when its read started,
    /// or when a fix in it was applied or undone. An older read never
    /// replaces it.
    stamp: u64,
    /// Where the skills of each skills finding live, by finding.
    scopes: HashMap<usize, Vec<(String, SkillScope)>>,
}

/// The main checkout of the repository `cwd` is in. Blocking: runs git.
fn repo_root(cwd: &Path) -> Option<PathBuf> {
    crate::git::worktrees(cwd)
        .ok()?
        .into_iter()
        .find(|w| w.is_main)
        .map(|w| w.path)
}

/// Where a fix applies and what else it covers: a server fix in the whole
/// project, from its main checkout (Claude Code's project, which its
/// environments share) with the session's own folder too; the rest where
/// the session ran.
fn fix_folders(fix: &Fix, cwd: &Path, root: Option<&Path>) -> (PathBuf, Vec<PathBuf>) {
    match fix {
        Fix::ServerOff { .. } => (root.unwrap_or(cwd).to_path_buf(), vec![cwd.to_path_buf()]),
        _ => (cwd.to_path_buf(), Vec::new()),
    }
}

/// The reports read so far, by Claude Code session id. The shell keeps them
/// across dialogs, so one opened again shows the last report at once while
/// it is read again; `session_report` only reads a changed transcript.
#[derive(Default)]
pub(in crate::shell) struct Coach {
    reads: Rc<RefCell<HashMap<String, Read>>>,
    clock: Rc<Cell<u64>>,
}

/// The next tick of `clock`.
fn tick(clock: &Cell<u64>) -> u64 {
    let n = clock.get() + 1;
    clock.set(n);
    n
}

/// The context split into what the grid shows, in tokens.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Split {
    setup: u64,
    /// Of `setup`, what was never called.
    unused: u64,
    messages: u64,
    tools: u64,
    free: u64,
}

/// `used` of `size` split into setup, tool results and the messages around
/// them. The report's numbers are estimates over the whole session, so each
/// is held to what is left of `used`.
fn split(used: u64, size: u64, setup: u64, unused: u64, tools: u64) -> Split {
    let setup = setup.min(used);
    let tools = tools.min(used - setup);
    Split {
        setup,
        unused: unused.min(setup),
        messages: used - setup - tools,
        tools,
        free: size.saturating_sub(used),
    }
}

/// How many of the grid's squares each part takes, in order: rounded on the
/// running total, so the parts never add up to more squares than there are.
fn squares(parts: &[u64], size: u64) -> Vec<usize> {
    let cells = (GRID_COLS * GRID_ROWS) as u64;
    if size == 0 {
        return vec![0; parts.len()];
    }
    let mut out = Vec::with_capacity(parts.len());
    let (mut sum, mut last) = (0u64, 0usize);
    for p in parts {
        sum += p;
        let edge = ((sum * cells + size / 2) / size).min(cells) as usize;
        out.push(edge - last);
        last = edge;
    }
    out
}

/// What kind of thing a block is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum What {
    Server,
    /// A server from the person's Claude account (`claude.ai Gmail`).
    Connector,
    Plugin,
    Skills,
    File,
    Hooks,
    /// The small ones, folded together.
    More,
}

impl What {
    fn icon(self) -> &'static str {
        match self {
            What::Server => "server",
            What::Connector => "globe",
            What::Plugin => "cube",
            What::Skills => "magic-wand01",
            What::File => "file01",
            What::Hooks => "flash",
            What::More => "more-horizontal",
        }
    }

    fn label(self) -> SharedString {
        match self {
            What::Server => t!("composer-coach-kind-server"),
            What::Connector => t!("composer-coach-kind-connector"),
            What::Plugin => t!("composer-coach-kind-plugin"),
            What::Skills => t!("composer-coach-kind-skills"),
            What::File => t!("composer-coach-kind-file"),
            What::Hooks => t!("composer-coach-kind-hooks"),
            What::More => t!("composer-coach-kind-more"),
        }
    }
}

/// One thing that rides along with every message.
#[derive(Clone, Debug, PartialEq)]
struct Block {
    what: What,
    name: String,
    /// Tokens it adds to every message.
    tokens: u64,
    /// Nothing in it was called this session.
    unused: bool,
    /// Calls to it this session (servers).
    calls: u64,
    /// Skills it holds, or items folded into `More`.
    count: usize,
    /// The finding whose fix turns it off.
    finding: Option<usize>,
    /// A server's or plugin's own name (for its logo), a file's path, or
    /// the names folded into `More`.
    detail: Vec<String>,
}

/// The plugin a `PluginOff` id names: `posthog@claude-plugins-official`.
fn plugin_short(id: &str) -> &str {
    id.split('@').next().unwrap_or(id)
}

/// What a server is called in the dialog: a plugin's by its own name, a
/// connector without its prefix.
fn server_name(name: &str) -> String {
    if let Some(rest) = name.strip_prefix("claude.ai ") {
        return rest.to_string();
    }
    match name.strip_prefix("plugin:").and_then(|r| r.split_once(':')) {
        Some((_, server)) => server.to_string(),
        None => name.to_string(),
    }
}

/// Everything that rides along with every message, largest first: a block
/// for each plugin turned off as a whole, each other server and file, the
/// skills never called, the skills called, and hooks.
fn blocks(report: &SessionReport) -> Vec<Block> {
    let mut out = Vec::new();
    let mut plugins_off: Vec<&str> = Vec::new();
    for (i, f) in report.findings.iter().enumerate() {
        if let Fix::PluginOff { id } = &f.fix {
            let p = plugin_short(id);
            plugins_off.push(p);
            let tokens = report
                .items
                .iter()
                .filter(|s| s.plugin.as_deref() == Some(p))
                .map(|s| s.tokens)
                .sum();
            out.push(Block {
                what: What::Plugin,
                name: p.to_string(),
                tokens,
                unused: true,
                calls: 0,
                count: 0,
                finding: Some(i),
                detail: vec![p.to_string()],
            });
        }
    }
    let finding_of =
        |want: &dyn Fn(&Fix) -> bool| report.findings.iter().position(|f| want(&f.fix));
    let (mut unused, mut used) = ((0u64, 0usize), (0u64, 0usize));
    let mut hooks = 0;
    for s in &report.items {
        if s.plugin
            .as_deref()
            .is_some_and(|p| plugins_off.contains(&p))
        {
            continue;
        }
        match s.kind {
            Kind::Server => out.push(Block {
                what: if s.name.starts_with("claude.ai ") {
                    What::Connector
                } else {
                    What::Server
                },
                name: server_name(&s.name),
                tokens: s.tokens,
                unused: s.unused(),
                calls: s.calls,
                count: 0,
                finding: finding_of(
                    &|f| matches!(f, Fix::ServerOff { name, .. } if *name == s.name),
                ),
                detail: vec![s.name.clone()],
            }),
            Kind::Skill if s.unused() => {
                unused.0 += s.tokens;
                unused.1 += 1;
            }
            Kind::Skill => {
                used.0 += s.tokens;
                used.1 += 1;
            }
            Kind::File => out.push(Block {
                what: What::File,
                name: Path::new(&s.name)
                    .file_name()
                    .map_or(s.name.clone(), |n| n.to_string_lossy().into_owned()),
                tokens: s.tokens,
                unused: false,
                calls: 0,
                count: 0,
                finding: None,
                detail: vec![s.name.clone()],
            }),
            Kind::Hook => hooks += s.tokens,
        }
    }
    let skills = |(tokens, n): (u64, usize), unused: bool, finding| Block {
        what: What::Skills,
        name: t!("composer-coach-skills-count", count = n).into(),
        tokens,
        unused,
        calls: 0,
        count: n,
        finding,
        detail: Vec::new(),
    };
    if unused.1 > 0 {
        out.push(skills(
            unused,
            true,
            finding_of(&|f| matches!(f, Fix::SkillsOff { .. })),
        ));
    }
    if used.1 > 0 {
        out.push(skills(used, false, None));
    }
    if hooks > 0 {
        out.push(Block {
            what: What::Hooks,
            name: What::Hooks.label().into(),
            tokens: hooks,
            unused: false,
            calls: 0,
            count: 0,
            finding: None,
            detail: Vec::new(),
        });
    }
    out.retain(|b| b.tokens > 0);
    out.sort_by(|a, b| b.tokens.cmp(&a.tokens).then_with(|| a.name.cmp(&b.name)));
    out
}

/// `blocks` with all but the `keep - 1` largest folded into one, so each
/// block left is big enough to name.
fn fold(mut blocks: Vec<Block>, keep: usize) -> Vec<Block> {
    if blocks.len() <= keep {
        return blocks;
    }
    let rest = blocks.split_off(keep.saturating_sub(1));
    blocks.push(Block {
        what: What::More,
        name: t!("composer-coach-more-blocks", count = rest.len()).into(),
        tokens: rest.iter().map(|b| b.tokens).sum(),
        unused: rest.iter().all(|b| b.unused),
        calls: 0,
        count: rest.len(),
        finding: None,
        detail: rest.iter().map(|b| b.name.clone()).collect(),
    });
    blocks
}

/// The finding that sets the subagent model. It is not setup sent with every
/// message, so it has no block: the Coach shows it as a card of its own.
fn subagent_finding(report: &SessionReport) -> Option<usize> {
    report
        .findings
        .iter()
        .position(|f| matches!(f.fix, Fix::SubagentModel { .. }))
}

/// Puts an applied subagent model fix back on its finding. Once the fix is
/// on, a fresh report sees the lighter model in settings and gives the
/// finding `Fix::None`; the card, with its Undo, stays while the saved
/// record is. The finding is the one the Opus subagents raise: no fix, and
/// the Opus context as its tokens.
fn restore_subagent_fix(report: &mut Arc<SessionReport>, applied: &[FixRecord]) {
    if subagent_finding(report).is_some() || report.subagents.opus_messages == 0 {
        return;
    }
    let Some(fix) = applied
        .iter()
        .find(|r| matches!(r.fix, Fix::SubagentModel { .. }) && r.cwd == report.cwd)
        .map(|r| r.fix.clone())
    else {
        return;
    };
    let opus = report.subagents.opus_context;
    if let Some(at) = report
        .findings
        .iter()
        .position(|f| f.fix == Fix::None && f.tokens == opus)
    {
        Arc::make_mut(report).findings[at].fix = fix;
    }
}

/// Tokens a fix takes off every message: what it turns off.
fn per_message(report: &SessionReport, fix: &Fix) -> u64 {
    report
        .items
        .iter()
        .filter(|s| match fix {
            Fix::ServerOff { name, .. } => s.kind == Kind::Server && s.name == *name,
            Fix::PluginOff { id } => s.plugin.as_deref() == Some(plugin_short(id)),
            Fix::SkillsOff { names } => s.kind == Kind::Skill && names.contains(&s.name),
            Fix::SubagentModel { .. } | Fix::None => false,
        })
        .map(|s| s.tokens)
        .sum()
}

/// Where a skills fix's skills live, in a few words: "53 yours · 3 here ·
/// 4 plugins". `plugins`: the unused plugin skills, which it leaves.
fn skills_reach(scopes: &[(String, SkillScope)], plugins: usize) -> String {
    let n = |want: SkillScope| scopes.iter().filter(|(_, s)| *s == want).count();
    let mut parts = Vec::new();
    let say = |k: usize, scope: SkillScope| match scope {
        SkillScope::User => t!("composer-coach-reach-yours", count = k),
        SkillScope::Project => t!("composer-coach-reach-here", count = k),
        SkillScope::Plugin => t!("composer-coach-reach-plugins", count = k),
        SkillScope::Unknown => t!("composer-coach-reach-built-in", count = k),
    };
    for (k, scope) in [
        (n(SkillScope::User), SkillScope::User),
        (n(SkillScope::Project), SkillScope::Project),
        (n(SkillScope::Plugin) + plugins, SkillScope::Plugin),
        (n(SkillScope::Unknown), SkillScope::Unknown),
    ] {
        if k > 0 {
            parts.push(say(k, scope).to_string());
        }
    }
    parts.join(" · ")
}

/// What turning skills off reaches, as a sentence for the confirmation.
fn skills_sentence(scopes: &[(String, SkillScope)], plugins: usize) -> String {
    let n = |want: SkillScope| scopes.iter().filter(|(_, s)| *s == want).count();
    let (user, project) = (n(SkillScope::User), n(SkillScope::Project));
    let mut parts = Vec::new();
    if user > 0 {
        parts.push(t!("composer-coach-skills-off-user", count = user).to_string());
    }
    if project > 0 {
        parts.push(t!("composer-coach-skills-off-project", count = project).to_string());
    }
    let plugins = plugins + n(SkillScope::Plugin);
    if plugins > 0 {
        parts.push(t!("composer-coach-skills-plugins-stay", count = plugins).to_string());
    }
    if parts.is_empty() {
        return String::new();
    }
    let mut s = parts.join("; ");
    if let Some(first) = s.get(..1) {
        s = first.to_uppercase() + &s[1..];
    }
    s + "."
}

/// What the fix's button says, short, in a card: `Turn off`, `Turn 56 off`,
/// `Turn off here` for a connector.
fn fix_button(what: What, fix: &Fix, total: usize) -> String {
    match fix {
        Fix::SkillsOff { names } if names.len() != total => {
            t!("composer-coach-turn-count-off", count = names.len()).into()
        }
        Fix::SubagentModel { model } => {
            t!("usage-fix-subagent-model-short", model = model.as_str()).into()
        }
        _ if what == What::Connector => t!("composer-coach-turn-off-here").into(),
        _ => t!("composer-coach-turn-off").into(),
    }
}

/// What the fix's button says in the inspector, where there is room to say
/// how far it goes.
fn fix_button_long(fix: &Fix, project: &str) -> String {
    match fix {
        Fix::ServerOff { .. } => t!("composer-coach-turn-off-in", project = project).into(),
        Fix::PluginOff { .. } => t!("composer-coach-turn-plugin-off").into(),
        Fix::SkillsOff { names } => {
            t!("composer-coach-turn-skills-off", count = names.len()).into()
        }
        Fix::SubagentModel { model } => {
            t!("usage-fix-subagent-model-button", model = model.as_str()).into()
        }
        Fix::None => String::new(),
    }
}

/// The confirmation's button: names what goes.
fn confirm_button(block: &Block, fix: &Fix) -> String {
    match fix {
        Fix::SkillsOff { names } => {
            t!("composer-coach-turn-skills-off", count = names.len()).into()
        }
        Fix::SubagentModel { model } => {
            t!("usage-fix-subagent-model-button", model = model.as_str()).into()
        }
        _ => t!("composer-coach-turn-name-off", name = &block.name).into(),
    }
}

/// What a fix does, said before it runs.
fn confirm_text(block: &Block, fix: &Fix, project: &str, reach: &str) -> String {
    match (block.what, fix) {
        (What::Connector, _) => t!("composer-coach-confirm-connector", project = project).into(),
        (_, Fix::ServerOff { .. }) => t!("composer-coach-confirm-server", project = project).into(),
        (_, Fix::PluginOff { .. }) => t!("composer-coach-confirm-plugin").into(),
        (_, Fix::SkillsOff { .. }) => t!("composer-coach-confirm-skills", reach = reach)
            .trim_start()
            .to_string(),
        (_, Fix::SubagentModel { model }) => t!(
            "usage-fix-subagent-model-coach-confirm",
            model = model.as_str()
        )
        .into(),
        _ => String::new(),
    }
}

/// What the inspector says about a block.
fn describe(block: &Block, project: &str, reach: &str) -> String {
    let calls = t!("composer-coach-calls", count = block.calls);
    match block.what {
        What::Server if block.unused => t!("composer-coach-describe-server-unused").into(),
        What::Server => t!("composer-coach-describe-server", calls = &*calls).into(),
        What::Connector => {
            let used = if block.unused {
                t!("composer-coach-no-call")
            } else {
                calls
            };
            t!(
                "composer-coach-describe-connector",
                used = &*used,
                project = project
            )
            .into()
        }
        What::Plugin => t!("composer-coach-describe-plugin").into(),
        What::Skills if block.unused => t!(
            "composer-coach-describe-skills-unused",
            skills = &block.name,
            reach = reach
        )
        .trim_end()
        .to_string(),
        What::Skills => t!("composer-coach-describe-skills", skills = &block.name).into(),
        What::File => t!(
            "composer-coach-describe-file",
            file = block
                .detail
                .first()
                .map_or(block.name.as_str(), |p| p.as_str())
        )
        .into(),
        What::Hooks => t!("composer-coach-describe-hooks").into(),
        What::More => t!(
            "composer-coach-describe-more",
            items = block.detail.join(", ")
        )
        .into(),
    }
}

/// Rectangles for `weights` in a `w` by `h` box, each about as square as it
/// can be: the list splits where its weight halves, along the longer side.
fn treemap(weights: &[f32], x: f32, y: f32, w: f32, h: f32) -> Vec<(f32, f32, f32, f32)> {
    match weights.len() {
        0 => return Vec::new(),
        1 => return vec![(x, y, w, h)],
        _ => {}
    }
    let total: f32 = weights.iter().sum::<f32>().max(f32::MIN_POSITIVE);
    let mut acc = 0.;
    let mut k = 1;
    for (i, v) in weights.iter().enumerate() {
        acc += v;
        if acc >= total / 2. || i + 2 == weights.len() {
            k = i + 1;
            break;
        }
    }
    let share = weights[..k].iter().sum::<f32>() / total;
    let mut out = if w >= h {
        let a = w * share;
        let mut v = treemap(&weights[..k], x, y, a, h);
        v.extend(treemap(&weights[k..], x + a, y, w - a, h));
        v
    } else {
        let a = h * share;
        let mut v = treemap(&weights[..k], x, y, w, a);
        v.extend(treemap(&weights[k..], x, y + a, w, h - a));
        v
    };
    out.truncate(weights.len());
    out
}

/// Diagonal lines over `bounds`, `/` every few pixels: "never used, can go",
/// told apart without its color.
fn paint_hatch(bounds: Bounds<Pixels>, color: Hsla, window: &mut Window) {
    let (w, h) = (bounds.size.width.as_f32(), bounds.size.height.as_f32());
    let o = bounds.origin;
    let step = 4.;
    let mut k = step / 2.;
    while k < w + h {
        // The points with x + y = k, held to the box.
        let (x0, y0) = ((k - h).max(0.), k.min(h));
        let (x1, y1) = (k.min(w), (k - w).max(0.));
        let mut p = PathBuilder::stroke(px(1.));
        p.move_to(point(o.x + px(x0), o.y + px(y0)));
        p.line_to(point(o.x + px(x1), o.y + px(y1)));
        if let Ok(path) = p.build() {
            window.paint_path(path, color);
        }
        k += step;
    }
}

/// An element that hatches the box it is put in.
fn hatch(color: Hsla) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |b: Bounds<Pixels>, _, window: &mut Window, _: &mut App| paint_hatch(b, color, window),
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// The data colors, from the theme's category hues.
fn setup_color() -> Hsla {
    gpui::rgb(theme::CATEGORY[0]).into()
}
fn messages_color() -> Hsla {
    gpui::rgb(theme::CATEGORY[2]).into()
}
fn tools_color() -> Hsla {
    gpui::rgb(theme::CATEGORY[3]).into()
}

/// One square of the window grid.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Cell2 {
    Setup,
    Unused,
    Messages,
    Tools,
    Free,
}

/// The window, a square for each 200th of it, with a dashed line at half.
fn window_grid(cells: Vec<Cell2>) -> impl IntoElement {
    let (setup, messages, tools) = (setup_color(), messages_color(), tools_color());
    let free = theme::border();
    let line = theme::text_subtle();
    let w = GRID_COLS as f32 * (CELL + GAP) - GAP;
    let h = GRID_ROWS as f32 * (CELL + GAP) - GAP;
    canvas(
        |_, _, _| {},
        move |b: Bounds<Pixels>, _, window: &mut Window, _: &mut App| {
            let o = b.origin;
            for (i, c) in cells.iter().enumerate() {
                let (col, row) = (i % GRID_COLS, i / GRID_COLS);
                let at = point(
                    o.x + px(col as f32 * (CELL + GAP)),
                    o.y + px(row as f32 * (CELL + GAP)),
                );
                let cell = Bounds::new(at, size(px(CELL), px(CELL)));
                let r = px(2.);
                match c {
                    Cell2::Setup | Cell2::Messages | Cell2::Tools => {
                        let color = match c {
                            Cell2::Setup => setup,
                            Cell2::Messages => messages,
                            _ => tools,
                        };
                        window.paint_quad(fill(cell, color).corner_radii(r));
                    }
                    Cell2::Unused => {
                        window.paint_quad(fill(cell, setup.opacity(0.22)).corner_radii(r));
                        paint_hatch(cell, setup, window);
                    }
                    Cell2::Free => window.paint_quad(gpui::quad(
                        cell,
                        r,
                        gpui::transparent_black(),
                        px(1.),
                        free,
                        BorderStyle::Solid,
                    )),
                }
            }
            // Past this line each message resends more than half a window.
            let y = o.y.as_f32() + (GRID_ROWS / 2) as f32 * (CELL + GAP) - GAP / 2.;
            let mut x = o.x.as_f32() - 4.;
            let end = o.x.as_f32() + b.size.width.as_f32() + 4.;
            while x < end {
                let mut p = PathBuilder::stroke(px(1.));
                p.move_to(point(px(x), px(y)));
                p.line_to(point(px((x + 3.).min(end)), px(y)));
                if let Ok(path) = p.build() {
                    window.paint_path(path, line);
                }
                x += 6.;
            }
        },
    )
    .w(px(w))
    .h(px(h))
    .flex_none()
}

/// Figures that line up in a column.
fn tabular(d: gpui::Div) -> gpui::Div {
    d.font_features(gpui::FontFeatures::new([(
        gpui::FontFeatureTag::expect_valid(*b"tnum"),
        1,
    )]))
}

/// A quiet card: the stat cards, the window, the fixes.
fn panel() -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .rounded(crate::ui::rad(ui::RADIUS_LG))
        .border_1()
        .border_color(theme::border_subtle())
        .bg(theme::fill_raised())
}

/// A legend's swatch: a square, hatched or outlined where the grid is.
fn swatch(color: Hsla, hatched: bool, outlined: bool) -> gpui::Div {
    div()
        .relative()
        .flex_none()
        .size(px(8.))
        .rounded(crate::ui::rad(2.))
        .overflow_hidden()
        .when(!hatched && !outlined, |d| d.bg(color))
        .when(hatched, |d| d.bg(color.opacity(0.22)).child(hatch(color)))
        .when(outlined, |d| d.border_1().border_color(theme::border()))
}

/// The icon of an item, in a small tile.
fn tile(what: What, size_px: f32) -> gpui::Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(size_px))
        .rounded(crate::ui::rad(ui::RADIUS_SM))
        .bg(theme::fill_selected())
        .child(icon(what.icon(), size_px * 0.58).text_color(theme::text_muted()))
}

/// A block's mark: a server's, connector's or plugin's logo, or the icon
/// of its kind. Connectors without a brand of their own are Claude's.
fn block_tile(b: &Block, size_px: f32) -> gpui::Div {
    use crate::logos::{Mark, mark, tile as logo};
    let name = b.detail.first().map_or(b.name.as_str(), |n| n.as_str());
    match b.what {
        What::Server | What::Plugin => logo(mark(name, ""), size_px),
        What::Connector => logo(
            match mark(name, "") {
                Mark::Letter { .. } => mark("claude", ""),
                m => m,
            },
            size_px,
        ),
        _ => tile(b.what, size_px),
    }
}

/// What the dialog asks of the shell.
pub(in crate::shell) enum ContextEvent {
    Dismissed,
    NewSession,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum View {
    Overview,
    EveryMessage,
}

/// Where one session's context goes.
pub(in crate::shell) struct ContextDialog {
    focus: FocusHandle,
    /// Claude Code's id for the session.
    session: String,
    /// The live session, for its title and what it reports.
    thread: Entity<crate::agent::Thread>,
    reads: Rc<RefCell<HashMap<String, Read>>>,
    clock: Rc<Cell<u64>>,
    loading: bool,
    view: View,
    /// The block the Every message view inspects, by kind and name, so it
    /// stays picked when the report is read again.
    picked: Option<(What, String)>,
    /// The finding whose fix waits for its second click.
    confirm: Option<usize>,
    /// The finding whose fix is being applied or undone.
    working: Option<usize>,
    /// The finding last turned off here, which the footer offers to undo.
    last: Option<usize>,
    /// Why the last fix or undo failed, under its finding.
    error: Option<(usize, SharedString)>,
    _thread: Subscription,
}

impl EventEmitter<ContextEvent> for ContextDialog {}

impl Focusable for ContextDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// What the views need from the report, worked out once a frame.
struct Facts {
    report: Arc<SessionReport>,
    /// Every block, largest first, before folding.
    blocks: Vec<Block>,
    /// The record of each finding's fix, when it is applied.
    applied: HashMap<usize, String>,
    /// The project server fixes reach, by its folder's name.
    project: String,
    /// What a skills fix reaches: short, and as a sentence.
    reach: (String, String),
    /// Setup tokens a message, the part never used, and what each message
    /// still carries now that the applied fixes are off.
    setup: u64,
    unused: u64,
    now: u64,
    /// `now` with every fix still offered.
    best: u64,
}

impl ContextDialog {
    fn new(
        session: String,
        thread: Entity<crate::agent::Thread>,
        coach: &Coach,
        cx: &mut Context<Self>,
    ) -> Self {
        // What the session reports (its context, its title) shows as it changes.
        let sub = cx.observe(&thread, |_, _, cx| cx.notify());
        let mut d = Self {
            focus: cx.focus_handle(),
            session,
            thread,
            reads: coach.reads.clone(),
            clock: coach.clock.clone(),
            loading: false,
            view: View::Overview,
            picked: None,
            confirm: None,
            working: None,
            last: None,
            error: None,
            _thread: sub,
        };
        d.read_report(cx);
        d
    }

    fn read(&self) -> Option<Read> {
        self.reads.borrow().get(&self.session).cloned()
    }

    /// Reads the report off the main thread, behind what was read before.
    fn read_report(&mut self, cx: &mut Context<Self>) {
        self.loading = true;
        let started = tick(&self.clock);
        let id = self.session.clone();
        cx.spawn(async move |this, cx| {
            let read = cx
                .background_spawn(crate::guard::task_or(
                    async move {
                        let report = crate::usage_where::session_report(&id).map(Arc::new);
                        let root = report.as_ref().and_then(|r| repo_root(&r.cwd));
                        let scopes = report
                            .as_ref()
                            .map(|r| {
                                r.findings
                                    .iter()
                                    .enumerate()
                                    .filter_map(|(i, f)| match &f.fix {
                                        Fix::SkillsOff { names } => {
                                            Some((i, context_fix::skill_scopes(names, &r.cwd)))
                                        }
                                        _ => None,
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();
                        Some(Read {
                            report,
                            applied: context_fix::applied(),
                            failed: false,
                            root,
                            stamp: started,
                            scopes,
                        })
                    },
                    |_| None,
                ))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.loading = false;
                let mut reads = this.reads.borrow_mut();
                match read {
                    // A read that started before the last change is stale.
                    Some(read) => {
                        if reads
                            .get(&this.session)
                            .is_none_or(|r| r.stamp < read.stamp)
                        {
                            reads.insert(this.session.clone(), read);
                        }
                    }
                    // What was read before stays; with nothing, say it failed.
                    None => {
                        reads.entry(this.session.clone()).or_insert(Read {
                            report: None,
                            applied: Vec::new(),
                            failed: true,
                            root: None,
                            stamp: started,
                            scopes: HashMap::new(),
                        });
                    }
                }
                drop(reads);
                cx.notify();
            });
        })
        .detach();
    }

    fn facts(&self, read: &Read) -> Option<Facts> {
        let mut report = read.report.clone()?;
        restore_subagent_fix(&mut report, &read.applied);
        let blocks = blocks(&report);
        let applied: HashMap<usize, String> = report
            .findings
            .iter()
            .enumerate()
            .filter_map(|(i, f)| {
                let at = fix_folders(&f.fix, &report.cwd, read.root.as_deref()).0;
                read.applied
                    .iter()
                    .find(|r| r.fix == f.fix && r.cwd == at)
                    .map(|r| (i, r.id.clone()))
            })
            .collect();
        let project = read
            .root
            .as_deref()
            .unwrap_or(&report.cwd)
            .file_name()
            .map_or(t!("composer-coach-this-project").to_string(), |n| {
                n.to_string_lossy().into_owned()
            });
        let plugin_skills = report
            .items
            .iter()
            .filter(|s| {
                s.kind == Kind::Skill
                    && s.unused()
                    && s.plugin.is_some()
                    && !blocks.iter().any(|b| {
                        b.what == What::Plugin && Some(b.name.as_str()) == s.plugin.as_deref()
                    })
            })
            .count();
        let scopes = report
            .findings
            .iter()
            .position(|f| matches!(f.fix, Fix::SkillsOff { .. }))
            .and_then(|i| read.scopes.get(&i))
            .cloned()
            .unwrap_or_default();
        let reach = (
            skills_reach(&scopes, plugin_skills),
            skills_sentence(&scopes, plugin_skills),
        );
        let setup = report.setup.total();
        let unused = blocks.iter().filter(|b| b.unused).map(|b| b.tokens).sum();
        let saved = |on: bool| -> u64 {
            report
                .findings
                .iter()
                .enumerate()
                .filter(|(i, f)| f.fix != Fix::None && applied.contains_key(i) == on)
                .map(|(_, f)| per_message(&report, &f.fix))
                .sum()
        };
        let now = setup.saturating_sub(saved(true));
        let best = now.saturating_sub(saved(false));
        Some(Facts {
            report,
            blocks,
            applied,
            project,
            reach,
            setup,
            unused,
            now,
            best,
        })
    }

    /// The first click on a fix asks again; the second applies it off the
    /// main thread.
    fn fix(&mut self, finding: usize, cx: &mut Context<Self>) {
        if self.working.is_some() {
            return;
        }
        if self.confirm != Some(finding) {
            self.confirm = Some(finding);
            self.error = None;
            cx.notify();
            return;
        }
        let Some(read) = self.read() else {
            return;
        };
        let Some(report) = read.report.clone() else {
            return;
        };
        let Some(f) = report.findings.get(finding) else {
            return;
        };
        let fix = f.fix.clone();
        let (folder, also) = fix_folders(&fix, &report.cwd, read.root.as_deref());
        self.confirm = None;
        self.working = Some(finding);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let done = cx
                .background_spawn(crate::guard::task_or(
                    async move {
                        context_fix::apply_with(&fix, &folder, Reach::Folder, &also)
                            .map_err(|e| e.to_string())
                    },
                    |_| Err(t!("composer-coach-error").to_string()),
                ))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.working = None;
                match done {
                    Ok(record) => {
                        if let Some(read) = this.reads.borrow_mut().get_mut(&this.session) {
                            read.applied.insert(0, record);
                            read.stamp = tick(&this.clock);
                        }
                        this.last = Some(finding);
                    }
                    Err(e) => this.error = Some((finding, e.into())),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Undoes an applied fix off the main thread.
    fn undo(&mut self, finding: usize, record: String, cx: &mut Context<Self>) {
        if self.working.is_some() {
            return;
        }
        self.confirm = None;
        self.error = None;
        self.working = Some(finding);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let id = record.clone();
            let done = cx
                .background_spawn(crate::guard::task_or(
                    async move { context_fix::undo(&id).map_err(|e| e.to_string()) },
                    |_| Err(t!("composer-coach-error").to_string()),
                ))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.working = None;
                match done {
                    Ok(()) => {
                        if let Some(read) = this.reads.borrow_mut().get_mut(&this.session) {
                            read.applied.retain(|r| r.id != record);
                            read.stamp = tick(&this.clock);
                        }
                        if this.last == Some(finding) {
                            this.last = None;
                        }
                    }
                    Err(e) => this.error = Some((finding, e.into())),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        self.confirm = None;
        cx.notify();
    }

    /// The fix's buttons where it is offered: its button, or confirm and
    /// cancel, or what it did and Undo.
    fn fix_actions(
        &self,
        id: &'static str,
        i: usize,
        label: String,
        confirm: String,
        record: Option<String>,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let working = self.working == Some(i);
        let busy = self.working.is_some();
        let model = self
            .read()
            .and_then(|r| {
                let mut report = r.report?;
                restore_subagent_fix(&mut report, &r.applied);
                Some(report)
            })
            .is_some_and(|r| subagent_finding(&r) == Some(i));
        let actions = div().flex().items_center().gap(crate::ui::sp(8.));
        match record {
            Some(rid) => actions
                .child(ui::text(
                    Type::Caption,
                    theme::success().into(),
                    if model {
                        t!("usage-fix-subagent-model-applied").to_string()
                    } else {
                        t!("composer-coach-turned-off").to_string()
                    },
                ))
                .child(
                    ui::button_with(
                        (id, i * 4),
                        Some("undo"),
                        if working {
                            t!("composer-coach-undoing")
                        } else {
                            t!("composer-coach-undo")
                        },
                        ui::ButtonKind::Ghost,
                        !busy,
                    )
                    .when(!busy, |d| {
                        d.on_click(cx.listener(move |this, _, _, cx| this.undo(i, rid.clone(), cx)))
                    }),
                ),
            None if self.confirm == Some(i) => actions
                .child(
                    ui::button((id, i * 4 + 1), confirm, ui::ButtonKind::Danger, true)
                        .on_click(cx.listener(move |this, _, _, cx| this.fix(i, cx))),
                )
                .child(
                    ui::button(
                        (id, i * 4 + 2),
                        t!("composer-coach-cancel"),
                        ui::ButtonKind::Ghost,
                        true,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.cancel(cx))),
                ),
            None => actions.child(
                ui::button(
                    (id, i * 4 + 3),
                    if working && model {
                        t!("usage-fix-subagent-model-working").to_string()
                    } else if working {
                        t!("composer-coach-turning-off").to_string()
                    } else {
                        label
                    },
                    ui::ButtonKind::Outline,
                    !busy,
                )
                .when(!busy, |d| {
                    d.on_click(cx.listener(move |this, _, _, cx| this.fix(i, cx)))
                }),
            ),
        }
    }

    fn error_for(&self, i: usize) -> Option<SharedString> {
        self.error
            .as_ref()
            .filter(|(at, _)| *at == i)
            .map(|(_, e)| e.clone())
    }

    /// A stat card: what it counts, the number, and a line under it.
    fn stat(
        label: SharedString,
        value: String,
        under: String,
        spark: Option<AnyElement>,
    ) -> gpui::Div {
        panel()
            .flex_1()
            .min_w_0()
            .gap(crate::ui::sp(2.))
            .px(crate::ui::sp(12.))
            .py(crate::ui::sp(10.))
            .child(ui::text(Type::Caption, theme::text_muted(), label))
            .child(
                div()
                    .flex()
                    .items_end()
                    .justify_between()
                    .gap(crate::ui::sp(8.))
                    .child(tabular(ui::text(Type::Title, theme::text(), value)))
                    .when_some(spark, |d, s| d.child(div().pb(crate::ui::sp(6.)).child(s))),
            )
            .child(tabular(ui::text(Type::Caption, theme::text_subtle(), under)).truncate())
    }

    fn render_stats(&self, f: &Facts, used: u64, size: u64, percent: u64) -> gpui::Div {
        let r = &f.report;
        let spark = (r.curve.len() >= 2).then(|| {
            let color: Hsla = if needs_attention(percent, Some(used)) {
                theme::attention().into()
            } else {
                theme::text_muted()
            };
            ui::sparkline(r.curve.iter().map(|v| *v as f64).collect(), color, 72., 22.)
                .into_any_element()
        });
        let top = r
            .tools
            .first()
            .map_or(t!("composer-coach-no-tool-results").to_string(), |t| {
                t!(
                    "composer-coach-top-tool",
                    tool = &t.tool,
                    tokens = count(t.tokens),
                    calls = t.calls
                )
                .to_string()
            });
        let subagent_card = (r.subagents.count > 0).then(|| {
            let detail = if r.subagents.opus_messages > 0 {
                crate::t!(
                    "coach-subagents-detail-opus",
                    count = r.subagents.count,
                    opus = r.subagents.opus_messages
                )
                .to_string()
            } else {
                crate::t!(
                    "coach-subagents-detail",
                    count = r.subagents.count,
                    messages = r.subagents.messages
                )
                .to_string()
            };
            Self::stat(
                crate::t!("coach-subagents-title"),
                count(r.subagents.context),
                detail,
                None,
            )
        });
        div()
            .flex()
            .gap(crate::ui::sp(8.))
            .child(Self::stat(
                t!("composer-coach-in-context"),
                count(used),
                t!(
                    "composer-coach-window-share-turns",
                    percent = percent,
                    size = count(size),
                    turns = r.messages
                )
                .to_string(),
                spark,
            ))
            .child(Self::stat(
                t!("composer-coach-every-message-stat"),
                count(f.setup),
                if f.unused > 0 {
                    t!("composer-coach-never-used-share", tokens = count(f.unused)).to_string()
                } else {
                    t!("composer-coach-all-used").to_string()
                },
                None,
            ))
            .child(Self::stat(
                t!("composer-coach-tool-results"),
                count(r.tools_total),
                top,
                None,
            ))
            .when_some(subagent_card, |d, card| d.child(card))
    }

    fn render_window(&self, parts: Split, size: u64) -> gpui::Div {
        let n = squares(
            &[
                parts.setup - parts.unused,
                parts.unused,
                parts.messages,
                parts.tools,
            ],
            size,
        );
        let mut cells = Vec::with_capacity(GRID_COLS * GRID_ROWS);
        for (kind, k) in [
            (Cell2::Setup, n[0]),
            (Cell2::Unused, n[1]),
            (Cell2::Messages, n[2]),
            (Cell2::Tools, n[3]),
        ] {
            cells.extend(std::iter::repeat_n(kind, k));
        }
        cells.resize(GRID_COLS * GRID_ROWS, Cell2::Free);
        let row = |sw: gpui::Div, name: SharedString, value: u64| {
            div()
                .flex()
                .items_center()
                .gap(crate::ui::sp(8.))
                .child(sw)
                .child(ui::text(Type::Caption, theme::text_muted(), name).flex_1())
                .child(tabular(ui::text(
                    Type::Caption,
                    theme::text_muted(),
                    count(value),
                )))
        };
        let unit = size / (GRID_COLS * GRID_ROWS) as u64;
        panel()
            .flex_none()
            .gap(crate::ui::sp(8.))
            .p(crate::ui::sp(12.))
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .justify_between()
                    .child(ui::text(
                        Type::Label,
                        theme::text(),
                        t!("composer-coach-window"),
                    ))
                    .child(tabular(ui::text(
                        Type::Caption,
                        theme::text_subtle(),
                        t!("composer-coach-square", tokens = count(unit)),
                    ))),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(crate::ui::sp(6.))
                    .child(window_grid(cells))
                    .child(ui::text(
                        Type::Caption,
                        theme::text_subtle(),
                        t!("composer-coach-half"),
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(crate::ui::sp(3.))
                    .pt(crate::ui::sp(2.))
                    .child(row(
                        swatch(setup_color(), false, false),
                        t!("composer-coach-legend-setup"),
                        parts.setup,
                    ))
                    .child(row(
                        swatch(setup_color(), true, false),
                        t!("composer-coach-legend-unused"),
                        parts.unused,
                    ))
                    .child(row(
                        swatch(messages_color(), false, false),
                        t!("composer-coach-legend-messages"),
                        parts.messages,
                    ))
                    .child(row(
                        swatch(tools_color(), false, false),
                        t!("composer-coach-tool-results"),
                        parts.tools,
                    ))
                    .child(row(
                        swatch(theme::border(), false, true),
                        t!("composer-coach-legend-free"),
                        parts.free,
                    )),
            )
    }

    /// The fixes worth the most per message, as cards.
    fn render_fixes(&self, f: &Facts, cx: &mut Context<Self>) -> gpui::Div {
        let fixes: Vec<&Block> = {
            let mut v: Vec<&Block> = f
                .blocks
                .iter()
                .filter(|b| {
                    b.finding
                        .is_some_and(|i| f.report.findings[i].fix != Fix::None)
                })
                .collect();
            v.sort_by_key(|b| {
                std::cmp::Reverse(per_message(
                    &f.report,
                    &f.report.findings[b.finding.unwrap_or(0)].fix,
                ))
            });
            v
        };
        let pending: u64 = fixes
            .iter()
            .filter_map(|b| b.finding)
            .filter(|i| !f.applied.contains_key(i))
            .map(|i| per_message(&f.report, &f.report.findings[i].fix))
            .sum();
        let open = |b: &&Block| {
            b.finding
                .is_some_and(|i| self.confirm == Some(i) || self.error_for(i).is_some())
        };
        let shown = if fixes.iter().take(FIX_CARDS).any(open) {
            FIX_CARDS - 1
        } else {
            FIX_CARDS
        };
        let more = fixes.len().saturating_sub(shown);
        let mut col = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(crate::ui::sp(6.))
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .gap(crate::ui::sp(6.))
                    .child(ui::text(
                        Type::Label,
                        theme::text(),
                        t!("composer-coach-fix-first"),
                    ))
                    .when(pending > 0, |d| {
                        d.child(tabular(ui::text(
                            Type::Caption,
                            theme::text_muted(),
                            t!(
                                "composer-coach-saves-every-message",
                                tokens = count(pending)
                            ),
                        )))
                    })
                    .child(div().flex_1())
                    .when(more > 0, |d| {
                        d.child(
                            ui::button(
                                "context-more-fixes",
                                t!("composer-coach-more-fixes", count = more),
                                ui::ButtonKind::Ghost,
                                true,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.view = View::EveryMessage;
                                cx.notify();
                            })),
                        )
                    }),
            );
        let subagent = subagent_finding(&f.report);
        if fixes.is_empty() && subagent.is_none() {
            return col.child(ui::text(
                Type::Caption,
                theme::text_subtle(),
                t!("composer-coach-nothing-to-fix"),
            ));
        }
        if let Some(i) = subagent {
            col = col.child(self.render_subagent_fix(f, i, cx));
        }
        for b in fixes.into_iter().take(shown) {
            let Some(i) = b.finding else { continue };
            let fix = &f.report.findings[i].fix;
            let per = per_message(&f.report, fix);
            let total = if b.what == What::Skills { b.count } else { 1 };
            let note = match b.what {
                What::Skills if !f.reach.0.is_empty() => f.reach.0.clone(),
                What::Server | What::Connector if b.unused => t!(
                    "composer-coach-never-called",
                    kind = b.what.label().to_string()
                )
                .to_string(),
                What::Plugin => t!("composer-coach-plugin-never-used").to_string(),
                _ => b.what.label().to_string(),
            };
            let record = f.applied.get(&i).cloned();
            let confirming = self.confirm == Some(i) && record.is_none();
            let error = self.error_for(i);
            col = col.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(crate::ui::sp(8.))
                    .px(crate::ui::sp(12.))
                    .py(crate::ui::sp(8.))
                    .rounded(crate::ui::rad(ui::RADIUS_LG))
                    .border_1()
                    .border_color(if confirming {
                        theme::border_strong()
                    } else {
                        theme::border_subtle()
                    })
                    .bg(theme::fill_raised())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(crate::ui::sp(12.))
                            .child(block_tile(b, 24.))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        ui::text(Type::Label, theme::text(), b.name.clone())
                                            .truncate(),
                                    )
                                    .child(
                                        ui::text(Type::Caption, theme::text_subtle(), note)
                                            .truncate(),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_none()
                                    .items_baseline()
                                    .gap(crate::ui::sp(3.))
                                    .child(tabular(ui::text(
                                        Type::Body,
                                        theme::text(),
                                        format!("−{}", count(per)),
                                    )))
                                    .child(ui::text(
                                        Type::Caption,
                                        theme::text_subtle(),
                                        t!("composer-coach-per-msg"),
                                    )),
                            )
                            .when(!confirming, |d| {
                                d.child(self.fix_actions(
                                    "context-card",
                                    i,
                                    fix_button(b.what, fix, total),
                                    confirm_button(b, fix),
                                    record.clone(),
                                    cx,
                                ))
                            }),
                    )
                    .when(confirming, |d| {
                        d.child(ui::text(
                            Type::Caption,
                            theme::text_muted(),
                            confirm_text(b, fix, &f.project, &f.reach.1),
                        ))
                        .child(self.fix_actions(
                            "context-card",
                            i,
                            String::new(),
                            confirm_button(b, fix),
                            None,
                            cx,
                        ))
                    })
                    .when_some(error, |d, e| {
                        d.child(ui::text(Type::Caption, theme::error().into(), e))
                    }),
            );
        }
        col
    }

    /// The card for the subagent model finding: it has no block, as it is not
    /// setup sent with every message.
    fn render_subagent_fix(&self, f: &Facts, i: usize, cx: &mut Context<Self>) -> gpui::Div {
        let finding = &f.report.findings[i];
        let record = f.applied.get(&i).cloned();
        let confirming = self.confirm == Some(i) && record.is_none();
        let (button, confirm, text) = match &finding.fix {
            Fix::SubagentModel { model } => (
                crate::t!("usage-fix-subagent-model-short", model = model.as_str()).to_string(),
                crate::t!("usage-fix-subagent-model-button", model = model.as_str()).to_string(),
                crate::t!(
                    "usage-fix-subagent-model-coach-confirm",
                    model = model.as_str()
                )
                .to_string(),
            ),
            _ => Default::default(),
        };
        div()
            .flex()
            .flex_col()
            .gap(crate::ui::sp(8.))
            .px(crate::ui::sp(12.))
            .py(crate::ui::sp(8.))
            .rounded(crate::ui::rad(ui::RADIUS_LG))
            .border_1()
            .border_color(if confirming {
                theme::border_strong()
            } else {
                theme::border_subtle()
            })
            .bg(theme::fill_raised())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(crate::ui::sp(12.))
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .size(px(24.))
                            .rounded(crate::ui::rad(ui::RADIUS_SM))
                            .bg(theme::fill_selected())
                            .child(icon("bot", 24. * 0.58).text_color(theme::text_muted())),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(
                                ui::text(Type::Label, theme::text(), finding.title.clone())
                                    .truncate(),
                            )
                            .child(
                                ui::text(
                                    Type::Caption,
                                    theme::text_subtle(),
                                    crate::t!("usage-fix-subagent-model-coach-note").to_string(),
                                )
                                .truncate(),
                            ),
                    )
                    .when(!confirming, |d| {
                        d.child(self.fix_actions(
                            "context-subagents",
                            i,
                            button,
                            confirm.clone(),
                            record.clone(),
                            cx,
                        ))
                    }),
            )
            .when(confirming, |d| {
                d.child(ui::text(Type::Caption, theme::text_muted(), text))
                    .child(self.fix_actions(
                        "context-subagents",
                        i,
                        String::new(),
                        confirm,
                        None,
                        cx,
                    ))
            })
            .when_some(self.error_for(i), |d, e| {
                d.child(ui::text(Type::Caption, theme::error().into(), e))
            })
    }

    fn render_overview(
        &self,
        f: &Facts,
        parts: Split,
        size: u64,
        wide: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        div()
            .flex()
            .when(!wide, |d| d.flex_col())
            .items_start()
            .gap(crate::ui::sp(12.))
            .child(self.render_window(parts, size))
            .child(self.render_fixes(f, cx).when(!wide, |d| d.w_full()))
    }

    fn render_every_message(
        &self,
        f: &Facts,
        inner: f32,
        map_h: f32,
        wide: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let shown = fold(f.blocks.clone(), BLOCKS);
        let picked = self
            .picked
            .as_ref()
            .and_then(|(w, n)| shown.iter().position(|b| b.what == *w && b.name == *n))
            .or_else(|| {
                shown
                    .iter()
                    .position(|b| b.finding.is_some_and(|i| !f.applied.contains_key(&i)))
            })
            .unwrap_or(0);
        let map_w = if wide {
            inner - INSPECTOR_W - 12.
        } else {
            inner
        };
        let weights: Vec<f32> = shown.iter().map(|b| b.tokens as f32).collect();
        let rects = treemap(&weights, 0., 0., map_w, map_h);
        let setup = setup_color();
        let mut map = div().relative().flex_none().w(px(map_w)).h(px(map_h));
        for (k, (b, (x, y, w, h))) in shown.iter().zip(rects).enumerate() {
            let applied = b.finding.is_some_and(|i| f.applied.contains_key(&i));
            let on = k == picked;
            let (bw, bh) = ((w - GAP).max(0.), (h - GAP).max(0.));
            let roomy = bw >= 64. && bh >= 44.;
            let label = t!(
                "composer-coach-block-label",
                name = &b.name,
                tokens = count(b.tokens)
            );
            let what = b.what;
            let name = b.name.clone();
            let block = div()
                .id(("context-block", k))
                // One of a few that exclude each other: picks what the inspector shows.
                .map(|d| ui::labelled(d, gpui::Role::RadioButton, label))
                .aria_toggled(ui::toggled(on))
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(bw))
                .h(px(bh))
                .rounded(crate::ui::rad(ui::RADIUS))
                .overflow_hidden()
                .cursor_pointer()
                .map(ui::focusable)
                .when(!applied && b.unused, |d| d.bg(setup.opacity(0.18)))
                .when(!applied && !b.unused, |d| d.bg(theme::fill_selected()))
                .when(applied, |d| {
                    d.border_1()
                        .border_dashed()
                        .border_color(theme::border_strong())
                })
                .when(on && !applied, |d| d.border_2().border_color(theme::text()))
                .when(on && applied, |d| d.border_color(theme::text()))
                .when(!applied && b.unused, |d| {
                    d.child(hatch(setup.opacity(0.45)))
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.picked = Some((what, name.clone()));
                    cx.notify();
                }));
            let content = div()
                .relative()
                .size_full()
                .flex()
                .flex_col()
                .justify_between()
                .p(crate::ui::sp(8.));
            let content = if applied {
                content.child(
                    div()
                        .flex()
                        .flex_col()
                        .child(
                            ui::text(Type::Caption, theme::text_subtle(), b.name.clone())
                                .line_through()
                                .truncate(),
                        )
                        .child(tabular(ui::text(
                            Type::Caption,
                            theme::success().into(),
                            t!("composer-coach-block-turned-off", tokens = count(b.tokens)),
                        ))),
                )
            } else if roomy {
                content.child(block_tile(b, 20.)).child(
                    div()
                        .flex()
                        .flex_col()
                        .min_w_0()
                        .child(ui::text(Type::Label, theme::text(), b.name.clone()).truncate())
                        .child(
                            div()
                                .flex()
                                .gap(crate::ui::sp(6.))
                                .child(tabular(ui::text(
                                    Type::Caption,
                                    theme::text_muted(),
                                    count(b.tokens),
                                )))
                                .when(b.unused && bw >= 110., |d| {
                                    d.child(ui::text(
                                        Type::Caption,
                                        theme::text_subtle(),
                                        t!("composer-coach-never-used"),
                                    ))
                                }),
                        ),
                )
            } else {
                content
            };
            map = map.child(block.child(content));
        }
        let inspector = shown.get(picked).map(|b| self.render_inspector(f, b, cx));
        div()
            .flex()
            .when(!wide, |d| d.flex_col())
            .items_start()
            .gap(crate::ui::sp(12.))
            .child(map)
            .when_some(inspector, |d, i| {
                d.child(
                    i.when(wide, |d| d.w(px(INSPECTOR_W)).h(px(map_h - GAP)))
                        .when(!wide, |d| d.w_full()),
                )
            })
    }

    fn render_inspector(&self, f: &Facts, b: &Block, cx: &mut Context<Self>) -> gpui::Div {
        let fix = b
            .finding
            .map(|i| (i, f.report.findings[i].fix.clone()))
            .filter(|(_, fix)| *fix != Fix::None);
        let per = fix
            .as_ref()
            .map_or(b.tokens, |(_, fix)| per_message(&f.report, fix));
        let turns = f.report.messages;
        let mut card = panel()
            .flex_none()
            .gap(crate::ui::sp(10.))
            .p(crate::ui::sp(12.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(crate::ui::sp(8.))
                    .child(block_tile(b, 22.))
                    .child(ui::text(Type::Label, theme::text(), b.name.clone()).truncate())
                    .child(ui::tag(b.what.label(), theme::text_muted())),
            )
            .child(ui::text(
                Type::Caption,
                theme::text_muted(),
                describe(b, &f.project, &f.reach.1),
            ))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(ui::text(
                        Type::Caption,
                        theme::text_subtle(),
                        t!("composer-coach-per-message"),
                    ))
                    .child(tabular(ui::text(
                        Type::Title,
                        theme::text(),
                        if fix.is_some() {
                            format!("−{}", count(per))
                        } else {
                            count(per)
                        },
                    )))
                    .when(fix.is_some() && turns > 0, |d| {
                        d.child(tabular(ui::text(
                            Type::Caption,
                            theme::text_subtle(),
                            t!(
                                "composer-coach-over-turns",
                                tokens = count(per.saturating_mul(turns)),
                                turns = turns
                            ),
                        )))
                    }),
            )
            .child(div().flex_1());
        if let Some((i, fix)) = fix {
            let record = f.applied.get(&i).cloned();
            card = card
                .when(self.confirm == Some(i) && record.is_none(), |d| {
                    d.child(ui::text(
                        Type::Caption,
                        theme::text_muted(),
                        confirm_text(b, &fix, &f.project, &f.reach.1),
                    ))
                })
                .child(self.fix_actions(
                    "context-inspect",
                    i,
                    fix_button_long(&fix, &f.project),
                    confirm_button(b, &fix),
                    record,
                    cx,
                ))
                .child(ui::text(
                    Type::Caption,
                    theme::text_subtle(),
                    t!("composer-coach-keeps-it"),
                ))
                .when_some(self.error_for(i), |d, e| {
                    d.child(ui::text(Type::Caption, theme::error().into(), e))
                });
        }
        card
    }

    /// The line at the bottom: what a message carries now and with every
    /// fix, what was just turned off with Undo, or, past half the window, a
    /// new session; and the hatching's legend.
    fn render_footer(
        &self,
        facts: Option<&Facts>,
        used: u64,
        percent: u64,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let half = needs_attention(percent, Some(used));
        let last = facts.zip(self.last).and_then(|(f, i)| {
            let record = f.applied.get(&i)?.clone();
            let name = f
                .blocks
                .iter()
                .find(|b| b.finding == Some(i))
                .map_or(t!("composer-coach-fix").to_string(), |b| b.name.clone());
            Some((f, i, record, name))
        });
        let mut left = div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(crate::ui::sp(8.));
        if let Some((f, i, record, name)) = last {
            let busy = self.working.is_some();
            left = left
                .child(icon("checkmark-circle02", 14.).text_color(theme::success()))
                .child(ui::text(
                    Type::Caption,
                    theme::success().into(),
                    t!("composer-coach-name-turned-off", name = name),
                ))
                .child(tabular(ui::text(
                    Type::Caption,
                    theme::text_muted(),
                    t!(
                        "composer-coach-now-was",
                        now = count(f.now),
                        was = count(f.setup)
                    ),
                )))
                .child(
                    ui::button_with(
                        "context-footer-undo",
                        Some("undo"),
                        t!("composer-coach-undo"),
                        ui::ButtonKind::Ghost,
                        !busy,
                    )
                    .when(!busy, |d| {
                        d.on_click(
                            cx.listener(move |this, _, _, cx| this.undo(i, record.clone(), cx)),
                        )
                    }),
                );
        } else if half {
            let past_half = percent > ATTENTION_PERCENT;
            let past = match (facts, past_half) {
                (Some(f), true) if f.best < f.now => t!(
                    "composer-coach-past-half-fixes",
                    used = count(used),
                    now = count(f.now),
                    best = count(f.best)
                ),
                (Some(f), true) => t!(
                    "composer-coach-past-half-new",
                    used = count(used),
                    now = count(f.now)
                ),
                (None, true) => t!("composer-coach-past-half", used = count(used)),
                (Some(f), false) if f.best < f.now => t!(
                    "composer-coach-past-200k-fixes",
                    used = count(used),
                    now = count(f.now),
                    best = count(f.best)
                ),
                (Some(f), false) => t!(
                    "composer-coach-past-200k-new",
                    used = count(used),
                    now = count(f.now)
                ),
                (None, false) => t!("composer-coach-past-200k", used = count(used)),
            };
            left = left
                .child(
                    div()
                        .flex_none()
                        .size(px(6.))
                        .rounded_full()
                        .bg(theme::attention()),
                )
                .child(
                    ui::text(Type::Caption, theme::text_muted(), past)
                        .flex_1()
                        .min_w_0(),
                );
        } else if let Some(f) = facts {
            left = left
                .child(ui::text(
                    Type::Caption,
                    theme::text_muted(),
                    t!("composer-coach-each-message-now"),
                ))
                .child(tabular(ui::text(Type::Label, theme::text(), count(f.now))))
                .when(f.best < f.now, |d| {
                    d.child(ui::text(Type::Caption, theme::text_subtle(), "→"))
                        .child(tabular(ui::text(Type::Label, theme::text(), count(f.best))))
                        .child(ui::text(
                            Type::Caption,
                            theme::text_muted(),
                            t!("composer-coach-with-every-fix"),
                        ))
                });
        }
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(crate::ui::sp(12.))
            .px(crate::ui::sp(16.))
            .py(crate::ui::sp(10.))
            .border_t_1()
            .border_color(theme::border_subtle())
            .child(left)
            .when(half, |d| {
                d.child(
                    ui::button(
                        "context-new-session",
                        t!("composer-coach-new-session"),
                        ui::ButtonKind::Primary,
                        true,
                    )
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(ContextEvent::NewSession))),
                )
            })
            .when(!half && self.view == View::EveryMessage, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(crate::ui::sp(6.))
                        .child(swatch(setup_color(), true, false))
                        .child(ui::text(
                            Type::Caption,
                            theme::text_subtle(),
                            t!("composer-coach-never-used"),
                        ))
                        .child(div().w(px(6.)))
                        .child(swatch(theme::fill_selected(), false, false))
                        .child(ui::text(
                            Type::Caption,
                            theme::text_subtle(),
                            t!("composer-coach-used"),
                        )),
                )
            })
    }
}

impl Render for ContextDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (title, usage) = {
            let t = self.thread.read(cx);
            (t.title(), t.usage().clone())
        };
        let read = self.read();
        let facts = read.as_ref().and_then(|r| self.facts(r));
        let report = facts.as_ref().map(|f| f.report.clone());
        let size = usage
            .context_size
            .or(report.as_ref().map(|r| r.window))
            .unwrap_or(0);
        let used = usage
            .context_used
            .or(report.as_ref().map(|r| r.peak))
            .unwrap_or(0);
        // From the numbers shown when the session reported none of its own.
        let percent = usage
            .context_percent()
            .unwrap_or_else(|| (used * 100).checked_div(size).unwrap_or(0));
        let parts = split(
            used,
            size,
            facts.as_ref().map_or(0, |f| f.setup),
            facts.as_ref().map_or(0, |f| f.unused),
            report.as_ref().map_or(0, |r| r.tools_total),
        );
        let vp = window.viewport_size();
        let width = WIDTH.min(vp.width.as_f32() - 24.);
        let height = MAX_HEIGHT.min(vp.height.as_f32() - 48.);
        let wide = width >= TWO_COLUMNS_FROM;
        // The panel's border and the body's padding.
        let inner = width - 2. - 32.;

        let mut body = div()
            .flex()
            .flex_col()
            .gap(crate::ui::sp(12.))
            .px(crate::ui::sp(16.))
            .pt(crate::ui::sp(12.))
            .pb(crate::ui::sp(14.));
        match &facts {
            None => {
                let why = if self.loading || read.is_none() {
                    t!("composer-coach-reading")
                } else if read.as_ref().is_some_and(|r| r.failed) {
                    t!("composer-coach-read-failed")
                } else {
                    t!("composer-coach-not-here")
                };
                body = body
                    .child(
                        div().flex().child(Self::stat(
                            t!("composer-coach-in-context"),
                            count(used),
                            t!(
                                "composer-coach-window-share",
                                percent = percent,
                                size = count(size)
                            )
                            .to_string(),
                            None,
                        )),
                    )
                    .child(ui::text(Type::Body, theme::text_subtle(), why));
            }
            Some(f) => {
                body = body.child(match self.view {
                    View::Overview => self
                        .render_stats(f, used, size, percent)
                        .when(!wide, |d| d.flex_wrap())
                        .into_any_element(),
                    View::EveryMessage => ui::text(
                        Type::Caption,
                        theme::text_muted(),
                        t!("composer-coach-every-message-intro"),
                    )
                    .into_any_element(),
                });
                body = body.child(match self.view {
                    View::Overview => self.render_overview(f, parts, size, wide, cx),
                    View::EveryMessage => {
                        let map_h = if wide {
                            (height - AROUND_TREEMAP).max(TREEMAP_MIN_H)
                        } else {
                            TREEMAP_MIN_H + 80.
                        };
                        self.render_every_message(f, inner, map_h, wide, cx)
                    }
                });
            }
        }

        let tabs = ui::segmented()
            .child(
                ui::segment(
                    "context-view-overview",
                    None,
                    t!("composer-coach-view-overview"),
                    self.view == View::Overview,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.view = View::Overview;
                    cx.notify();
                })),
            )
            .child(
                ui::segment(
                    "context-view-every",
                    None,
                    t!("composer-coach-view-every-message"),
                    self.view == View::EveryMessage,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.view = View::EveryMessage;
                    cx.notify();
                })),
            );

        ui::modal_panel("context-dialog", width, t!("composer-coach-title"))
            .h(px(height))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, _, cx| {
                if ev.keystroke.key == "escape" {
                    // Escape steps out of a confirmation first.
                    if this.confirm.is_some() {
                        this.cancel(cx);
                    } else {
                        cx.emit(ContextEvent::Dismissed)
                    }
                }
            }))
            .child(ui::modal_header(
                title,
                Some(t!("composer-coach-subtitle")),
                ui::close_button("context-dialog-close")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(ContextEvent::Dismissed))),
            ))
            .when(facts.is_some(), |d| {
                d.child(
                    div()
                        .flex()
                        .flex_none()
                        .px(crate::ui::sp(16.))
                        .pt(crate::ui::sp(12.))
                        .child(tabs),
                )
            })
            .child(
                div()
                    .id("context-dialog-body")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(body),
            )
            .child(self.render_footer(facts.as_ref(), used, percent, cx))
    }
}

impl Shell {
    /// Opens where the composer's session's context goes.
    pub(super) fn open_context_coach(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(thread) = self.composer_thread() else {
            return;
        };
        let Some(session) = thread.read(cx).session_id().map(str::to_string) else {
            return;
        };
        self.menu = None;
        let dialog = cx.new(|cx| ContextDialog::new(session, thread, &self.coach, cx));
        let sub = cx.subscribe_in(
            &dialog,
            window,
            |this, _, ev: &ContextEvent, window, cx| match ev {
                ContextEvent::Dismissed => this.close_modal(window, cx),
                ContextEvent::NewSession => {
                    this.close_modal(window, cx);
                    let _ = this.run_action(Act::NewSession, Caller::Person, None, window, cx);
                }
            },
        );
        window.focus(&dialog.focus_handle(cx), cx);
        self.modal = Some((Modal::Context(dialog), sub));
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usage_where::{Finding, Place, Setup, SetupTokens};

    #[test]
    fn the_context_wants_attention_past_half_or_200k() {
        assert!(!needs_attention(50, None));
        assert!(needs_attention(51, None));
        assert!(!needs_attention(20, Some(199_999)));
        assert!(needs_attention(20, Some(200_000)));
    }

    #[test]
    fn only_claude_code_sessions_here_have_a_breakdown() {
        assert!(has_detail(AgentKind::Claude, false, Some("s")));
        assert!(!has_detail(AgentKind::Claude, true, Some("s")));
        assert!(!has_detail(AgentKind::Claude, false, None));
        assert!(!has_detail(AgentKind::Codex, false, Some("s")));
    }

    #[test]
    fn the_split_never_counts_more_than_is_used() {
        assert_eq!(
            split(100_000, 200_000, 20_000, 5_000, 30_000),
            Split {
                setup: 20_000,
                unused: 5_000,
                messages: 50_000,
                tools: 30_000,
                free: 100_000,
            }
        );
        // Compacted: the session's tool results are more than its context holds now.
        assert_eq!(
            split(40_000, 200_000, 25_000, 30_000, 90_000),
            Split {
                setup: 25_000,
                unused: 25_000,
                messages: 0,
                tools: 15_000,
                free: 160_000,
            }
        );
        assert_eq!(split(10, 5, 50, 0, 0).free, 0);
    }

    #[test]
    fn the_grid_rounds_on_the_running_total() {
        // 612k of 1M: 47k setup (42k unused), 148k messages, 417k tools.
        let n = squares(&[5_000, 42_000, 148_000, 417_000], 1_000_000);
        assert_eq!(n.iter().sum::<usize>(), 122);
        assert_eq!(n, vec![1, 8, 30, 83]);
        // Never more squares than the grid has.
        assert_eq!(squares(&[900, 900], 1_000).iter().sum::<usize>(), 200);
        assert_eq!(squares(&[5], 0), vec![0]);
    }

    #[test]
    fn a_server_fix_covers_the_whole_project_and_the_session_folder() {
        let server = Fix::ServerOff {
            name: "figma".into(),
            plugin: None,
        };
        let skills = Fix::SkillsOff {
            names: vec!["a".into()],
        };
        let (env, root) = (Path::new("/w/app-env"), Path::new("/w/app"));
        assert_eq!(
            fix_folders(&server, env, Some(root)),
            (root.to_path_buf(), vec![env.to_path_buf()])
        );
        assert_eq!(
            fix_folders(&server, root, Some(root)),
            (root.to_path_buf(), vec![root.to_path_buf()])
        );
        assert_eq!(
            fix_folders(&server, env, None),
            (env.to_path_buf(), vec![env.to_path_buf()])
        );
        assert_eq!(
            fix_folders(&skills, env, Some(root)),
            (env.to_path_buf(), vec![])
        );
    }

    fn item(kind: Kind, name: &str, tokens: u64, calls: u64) -> Setup {
        Setup {
            kind: kind.clone(),
            name: name.into(),
            plugin: match kind {
                Kind::Skill => name.split_once(':').map(|(p, _)| p.to_string()),
                Kind::Server => name
                    .strip_prefix("plugin:")
                    .and_then(|r| r.split_once(':'))
                    .map(|(p, _)| p.to_string()),
                _ => None,
            },
            tokens,
            sessions: 1,
            used_in: u64::from(calls > 0),
            calls,
            total: tokens * 10,
            last_used: None,
            projects: Vec::new(),
        }
    }

    fn finding(fix: Fix) -> Finding {
        Finding {
            title: String::new(),
            suggestion: String::new(),
            place: Place::Nothing,
            tokens: 1,
            fix,
            projects: Vec::new(),
        }
    }

    fn report() -> SessionReport {
        SessionReport {
            session: "s".into(),
            title: "t".into(),
            cwd: "/w/app".into(),
            model: "claude-opus-5-5".into(),
            at: 0,
            messages: 186,
            first: 47_000,
            setup: SetupTokens::default(),
            items: vec![
                item(Kind::Server, "runpod", 22_000, 0),
                item(Kind::Server, "claude.ai Gmail", 6_000, 0),
                item(Kind::Server, "doop", 3_000, 4),
                item(Kind::Server, "plugin:posthog:posthog", 2_000, 0),
                item(Kind::Skill, "posthog:query", 1_000, 0),
                item(Kind::Skill, "ship-pr", 500, 0),
                item(Kind::Skill, "loop", 300, 0),
                item(Kind::Skill, "superpowers:tdd", 200, 0),
                item(Kind::Skill, "release-notes", 400, 2),
                item(Kind::File, "/w/app/AGENTS.md", 4_500, 0),
                item(Kind::Hook, "hooks", 100, 0),
            ],
            findings: vec![
                finding(Fix::ServerOff {
                    name: "runpod".into(),
                    plugin: None,
                }),
                finding(Fix::PluginOff {
                    id: "posthog@official".into(),
                }),
                finding(Fix::SkillsOff {
                    names: vec!["ship-pr".into(), "loop".into()],
                }),
                finding(Fix::ServerOff {
                    name: "claude.ai Gmail".into(),
                    plugin: None,
                }),
            ],
            peak: 612_000,
            window: 1_000_000,
            tools: Vec::new(),
            tools_total: 0,
            curve: Vec::new(),
            subagents: Default::default(),
        }
    }

    #[test]
    fn the_subagent_model_fix_has_a_card_but_no_block() {
        let mut r = report();
        assert_eq!(subagent_finding(&r), None);
        r.findings.push(finding(Fix::SubagentModel {
            model: "sonnet".into(),
        }));
        let at = r.findings.len() - 1;
        assert_eq!(subagent_finding(&r), Some(at));
        assert!(blocks(&r).iter().all(|b| b.finding != Some(at)));
        assert_eq!(per_message(&r, &r.findings[at].fix), 0);
    }

    /// A saved record of `fix` applied in `cwd`. Its undo is private to the
    /// core, so it is read back from the stored form.
    fn applied_record(fix: Fix, cwd: &str) -> FixRecord {
        serde_json::from_value(serde_json::json!({
            "id": "r1",
            "fix": fix,
            "reach": Reach::Folder,
            "cwd": cwd,
            "at": 1,
            "undo": {"kind": "plugin_on", "id": "x"},
        }))
        .unwrap()
    }

    #[test]
    fn an_applied_subagent_fix_keeps_its_card_after_the_report_is_read_again() {
        let fix = Fix::SubagentModel {
            model: "sonnet".into(),
        };
        let record = applied_record(fix.clone(), "/w/app");
        let mut r = report();
        r.subagents.opus_messages = 4;
        r.subagents.opus_context = 90_000;
        // The fresh report: settings already name Sonnet, so no fix.
        let mut opus = finding(Fix::None);
        opus.tokens = 90_000;
        r.findings.push(opus);
        let at = r.findings.len() - 1;
        assert_eq!(subagent_finding(&r), None);

        let mut other = Arc::new(r.clone());
        restore_subagent_fix(&mut other, &[applied_record(fix.clone(), "/w/other")]);
        assert_eq!(subagent_finding(&other), None, "another folder's record");
        restore_subagent_fix(&mut other, &[]);
        assert_eq!(subagent_finding(&other), None, "no record");

        let mut r = Arc::new(r);
        restore_subagent_fix(&mut r, &[record]);
        assert_eq!(subagent_finding(&r), Some(at));
        assert_eq!(r.findings[at].fix, fix);
    }

    #[test]
    fn what_rides_along_is_one_block_per_thing_to_turn_off() {
        let r = report();
        let b = blocks(&r);
        let names: Vec<(&str, What, bool, Option<usize>)> = b
            .iter()
            .map(|b| (b.name.as_str(), b.what, b.unused, b.finding))
            .collect();
        assert_eq!(
            names,
            [
                ("runpod", What::Server, true, Some(0)),
                ("Gmail", What::Connector, true, Some(3)),
                ("AGENTS.md", What::File, false, None),
                ("doop", What::Server, false, None),
                ("posthog", What::Plugin, true, Some(1)),
                ("3 skills", What::Skills, true, Some(2)),
                ("1 skill", What::Skills, false, None),
                ("Hooks", What::Hooks, false, None),
            ]
        );
        // The plugin's server and skill are inside its block, not their own.
        assert_eq!(b[4].tokens, 3_000);
        let folded = fold(b, 6);
        assert_eq!(folded.len(), 6);
        assert_eq!(folded[5].name, "+3 more");
        assert_eq!(folded[5].tokens, 1_000 + 400 + 100);
        assert!(!folded[5].unused);
    }

    #[test]
    fn a_fix_saves_what_it_turns_off_on_every_message() {
        let r = report();
        assert_eq!(per_message(&r, &r.findings[0].fix), 22_000);
        assert_eq!(per_message(&r, &r.findings[1].fix), 3_000);
        // Only the skills it moves: a plugin's stays.
        assert_eq!(per_message(&r, &r.findings[2].fix), 800);
        assert_eq!(per_message(&r, &Fix::None), 0);
    }

    #[test]
    fn skills_say_how_far_they_turn_off() {
        use SkillScope::*;
        let of = |s: &[SkillScope]| -> Vec<(String, SkillScope)> {
            s.iter().map(|s| ("x".to_string(), *s)).collect()
        };
        assert_eq!(
            skills_reach(&of(&[User, User, Project]), 4),
            "2 yours · 1 here · 4 plugins"
        );
        assert_eq!(skills_reach(&of(&[Unknown]), 0), "1 built in");
        assert_eq!(
            skills_sentence(&of(&[User, User, Project]), 1),
            "2 of yours go off in every project; 1 only here; 1 from plugins stay (turn the \
             plugin off instead)."
        );
        assert_eq!(skills_sentence(&[], 0), "");
    }

    #[test]
    fn each_fix_button_says_how_far_it_goes() {
        let skills = |n: usize| Fix::SkillsOff {
            names: (0..n).map(|i| format!("s{i}")).collect(),
        };
        let server = Fix::ServerOff {
            name: "runpod".into(),
            plugin: None,
        };
        assert_eq!(fix_button(What::Skills, &skills(56), 60), "Turn 56 off");
        assert_eq!(fix_button(What::Skills, &skills(3), 3), "Turn off");
        assert_eq!(fix_button(What::Server, &server, 1), "Turn off");
        assert_eq!(fix_button(What::Connector, &server, 1), "Turn off here");
        assert_eq!(fix_button_long(&server, "arakunai"), "Turn off in arakunai");
        assert_eq!(fix_button_long(&skills(1), "x"), "Turn the skill off");
    }

    #[test]
    fn the_treemap_fills_its_box_without_overlap() {
        let r = treemap(&[22., 8., 6., 4.5, 3.2, 3.5], 0., 0., 476., 290.);
        assert_eq!(r.len(), 6);
        let area: f32 = r.iter().map(|(_, _, w, h)| w * h).sum();
        assert!((area - 476. * 290.).abs() < 1.);
        // The largest takes about its share.
        let share = r[0].2 * r[0].3 / (476. * 290.);
        assert!((share - 22. / 47.2).abs() < 0.01, "{share}");
        for (x, y, w, h) in &r {
            assert!(*x >= 0. && *y >= 0. && x + w <= 476.01 && y + h <= 290.01);
        }
        assert!(treemap(&[], 0., 0., 1., 1.).is_empty());
    }
}
