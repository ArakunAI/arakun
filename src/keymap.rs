//! Every keyboard shortcut in one table. The window's bindings, the cheat
//! sheet in Settings › Keyboard shortcuts and docs/shortcuts.md all come
//! from `SHORTCUTS`, so they cannot disagree.
//!
//! Keys are written the Windows and Linux way ("ctrl-shift-t");
//! `platform::keystroke` and `platform::shortcut_label` make them macOS ones.
//! A key means one thing everywhere: the palette binds no key the window
//! already uses for something else (a test checks).

use gpui::{App, KeyBinding};

use crate::l10n::Text;
use crate::{palette, platform, shell};

/// Makes the binding for one key of a row.
type Make = fn(&'static str, Option<&str>) -> KeyBinding;

/// What one key of a row does.
#[derive(Clone, Copy)]
struct Bind {
    /// Makes the key's gpui binding; `None` when a view reads the key itself.
    make: Option<Make>,
    /// The entry of `crate::actions` the key runs; `None` for a local key,
    /// which only moves focus, the selection or the text cursor in its view.
    action: Option<&'static str>,
}

/// A bound key that runs an action of the list.
macro_rules! act {
    ($action:expr, $name:literal) => {
        Bind {
            make: Some((|keys, context| KeyBinding::new(keys, $action, context)) as Make),
            action: Some($name),
        }
    };
}

/// A bound key that its view handles on its own selected row: local.
macro_rules! local {
    ($action:expr) => {
        Bind {
            make: Some((|keys, context| KeyBinding::new(keys, $action, context)) as Make),
            action: None,
        }
    };
}

/// One line of the cheat sheet, and the bindings behind it.
pub struct Shortcut {
    /// The cheat sheet's heading, and docs/shortcuts.md's.
    pub group: Text,
    /// What the keys do. Rows of a group with the same label show as one line.
    pub label: Text,
    /// Where the keys work, as a gpui key context. Empty when a view reads the
    /// keys itself (the composer, the GitHub tab, the terminal): then the row
    /// only shows them.
    pub context: &'static str,
    pub keys: &'static [&'static str],
    /// One per key, or one for all of them; none for a local row a view reads.
    binds: &'static [Bind],
}

const NOT_TERMINAL: &str = "Shell && !Terminal";
/// Where the keys that move through a session apply: a terminal and a page
/// keep their own Page Up and Page Down.
const SESSION_KEYS: &str = "Shell && !Terminal && !Browser";
const ARROWS: [&str; 4] = ["left", "right", "up", "down"];

/// A row the window binds.
const fn bound(
    group: Text,
    label: Text,
    context: &'static str,
    keys: &'static [&'static str],
    binds: &'static [Bind],
) -> Shortcut {
    Shortcut {
        group,
        label,
        context,
        keys,
        binds,
    }
}

/// A row a view handles itself that is local: the table only lists it.
const fn shown(group: Text, label: Text, keys: &'static [&'static str]) -> Shortcut {
    Shortcut {
        group,
        label,
        context: "",
        keys,
        binds: &[],
    }
}

/// A row a view handles itself that runs an action of the list. The view
/// acts on its own picked item, calling what the action calls.
const fn shown_act(
    group: Text,
    label: Text,
    keys: &'static [&'static str],
    binds: &'static [Bind],
) -> Shortcut {
    Shortcut {
        group,
        label,
        context: "",
        keys,
        binds,
    }
}

/// The action a view's own key runs.
const fn by_view(action: &'static str) -> Bind {
    Bind {
        make: None,
        action: Some(action),
    }
}

const NAVIGATE: Text = Text::Key("keymap-group-navigate");
const PROJECTS: Text = Text::Key("keymap-group-projects");
const TABS: Text = Text::Key("keymap-group-tabs");
const TERMINAL: Text = Text::Key("keymap-group-terminal");
const SCREEN: Text = Text::Key("keymap-group-screen");
const PALETTE: Text = Text::Key("keymap-group-palette");
const COMPOSER: Text = Text::Key("keymap-group-composer");
const GITHUB: Text = Text::Key("keymap-group-github");
const CHANGES: Text = Text::Key("keymap-group-changes");
const AUTOMATIONS: Text = Text::Key("keymap-group-automations");

/// Keys a shell needs (ctrl-w, ctrl-t, alt-arrows...) stay with the terminal
/// (`!Terminal`); on macOS `bind` makes most of them Cmd chords, which a shell
/// never sees.
pub const SHORTCUTS: &[Shortcut] = &[
    bound(
        NAVIGATE,
        Text::Key("keymap-open-palette"),
        NOT_TERMINAL,
        &["ctrl-k", "ctrl-p"],
        &[act!(shell::QuickSwitch, "open-palette")],
    ),
    bound(
        NAVIGATE,
        Text::Key("keymap-environment-prev-next"),
        NOT_TERMINAL,
        &["alt-up", "alt-down"],
        &[
            act!(shell::PrevEnvironment, "prev-env"),
            act!(shell::NextEnvironment, "next-env"),
        ],
    ),
    bound(
        NAVIGATE,
        Text::Key("keymap-tab-back-forward"),
        NOT_TERMINAL,
        &["alt-left", "alt-right"],
        &[
            act!(shell::GoBackTab, "tab-back"),
            act!(shell::GoForwardTab, "tab-forward"),
        ],
    ),
    bound(
        NAVIGATE,
        Text::Key("keymap-toggle-sidebar"),
        NOT_TERMINAL,
        &["ctrl-b"],
        &[act!(shell::ToggleSidebar, "toggle-sidebar")],
    ),
    bound(
        NAVIGATE,
        Text::Key("keymap-toggle-workspace"),
        NOT_TERMINAL,
        &["ctrl-alt-b"],
        &[act!(shell::TogglePanel, "toggle-panel")],
    ),
    bound(
        NAVIGATE,
        Text::Key("keymap-workspace-session-tab"),
        NOT_TERMINAL,
        &["ctrl-alt-s"],
        &[act!(shell::ToggleSubagents, "toggle-subagents")],
    ),
    bound(
        NAVIGATE,
        Text::Key("keymap-search-session"),
        "Shell && !Terminal && !Browser",
        &["ctrl-f"],
        &[act!(shell::FindInChat, "search-session")],
    ),
    bound(
        NAVIGATE,
        Text::Key("keymap-session-page"),
        SESSION_KEYS,
        &["pageup", "pagedown"],
        &[
            act!(shell::SessionPageUp, "session-page-up"),
            act!(shell::SessionPageDown, "session-page-down"),
        ],
    ),
    bound(
        NAVIGATE,
        Text::Key("keymap-session-prompts"),
        SESSION_KEYS,
        &["shift-pageup", "shift-pagedown"],
        &[
            act!(shell::PrevPrompt, "prev-prompt"),
            act!(shell::NextPrompt, "next-prompt"),
        ],
    ),
    bound(
        NAVIGATE,
        Text::Key("keymap-jump-to-latest"),
        SESSION_KEYS,
        &["ctrl-end"],
        &[act!(shell::JumpToLatest, "jump-to-latest")],
    ),
    bound(
        NAVIGATE,
        Text::Key("keymap-open-pin"),
        "Shell",
        &[
            "ctrl-alt-1",
            "ctrl-alt-2",
            "ctrl-alt-3",
            "ctrl-alt-4",
            "ctrl-alt-5",
            "ctrl-alt-6",
            "ctrl-alt-7",
            "ctrl-alt-8",
            "ctrl-alt-9",
        ],
        &[
            act!(palette::Pinned1, "pinned"),
            act!(palette::Pinned2, "pinned"),
            act!(palette::Pinned3, "pinned"),
            act!(palette::Pinned4, "pinned"),
            act!(palette::Pinned5, "pinned"),
            act!(palette::Pinned6, "pinned"),
            act!(palette::Pinned7, "pinned"),
            act!(palette::Pinned8, "pinned"),
            act!(palette::Pinned9, "pinned"),
        ],
    ),
    bound(
        NAVIGATE,
        Text::Key("keymap-settings"),
        "Shell",
        &["ctrl-,"],
        &[act!(shell::OpenSettings, "settings")],
    ),
    bound(
        PROJECTS,
        Text::Key("keymap-new-session"),
        NOT_TERMINAL,
        &["ctrl-t"],
        &[act!(shell::NewSession, "new-session")],
    ),
    bound(
        PROJECTS,
        Text::Key("keymap-new-chat"),
        NOT_TERMINAL,
        &["ctrl-shift-j"],
        &[act!(shell::NewChat, "new-chat")],
    ),
    bound(
        PROJECTS,
        Text::Key("keymap-new-environment-now"),
        "Shell",
        &["ctrl-shift-n"],
        &[act!(shell::NewEnvironment, "new-env")],
    ),
    bound(
        PROJECTS,
        Text::Key("keymap-new-environment-ask"),
        NOT_TERMINAL,
        &["ctrl-alt-n"],
        &[act!(shell::NewEnvironmentWithOptions, "new-env-options")],
    ),
    bound(
        PROJECTS,
        Text::Key("keymap-project-sessions"),
        NOT_TERMINAL,
        &[
            "alt-1", "alt-2", "alt-3", "alt-4", "alt-5", "alt-6", "alt-7", "alt-8", "alt-9",
        ],
        &[
            act!(shell::ProjectSessions1, "project-sessions"),
            act!(shell::ProjectSessions2, "project-sessions"),
            act!(shell::ProjectSessions3, "project-sessions"),
            act!(shell::ProjectSessions4, "project-sessions"),
            act!(shell::ProjectSessions5, "project-sessions"),
            act!(shell::ProjectSessions6, "project-sessions"),
            act!(shell::ProjectSessions7, "project-sessions"),
            act!(shell::ProjectSessions8, "project-sessions"),
            act!(shell::ProjectSessions9, "project-sessions"),
        ],
    ),
    bound(
        PROJECTS,
        Text::Key("keymap-add-project"),
        NOT_TERMINAL,
        &["ctrl-o"],
        &[act!(shell::AddProject, "add-project")],
    ),
    bound(
        TABS,
        Text::Key("keymap-close-tab"),
        NOT_TERMINAL,
        &["ctrl-w"],
        &[act!(shell::CloseTab, "close-tab")],
    ),
    bound(
        TABS,
        Text::Key("keymap-reopen-tab"),
        NOT_TERMINAL,
        &["ctrl-alt-t"],
        &[act!(shell::ReopenClosedTab, "reopen-tab")],
    ),
    bound(
        TABS,
        Text::Key("keymap-tab-next-prev"),
        "Shell",
        &["ctrl-tab", "ctrl-shift-tab", "ctrl-pagedown", "ctrl-pageup"],
        &[
            act!(shell::NextTab, "next-tab"),
            act!(shell::PrevTab, "prev-tab"),
            act!(shell::NextTab, "next-tab"),
            act!(shell::PrevTab, "prev-tab"),
        ],
    ),
    bound(
        TABS,
        Text::Key("keymap-go-to-tab"),
        "Shell",
        &[
            "ctrl-1", "ctrl-2", "ctrl-3", "ctrl-4", "ctrl-5", "ctrl-6", "ctrl-7", "ctrl-8",
            "ctrl-9",
        ],
        &[
            act!(shell::SelectTab1, "select-tab"),
            act!(shell::SelectTab2, "select-tab"),
            act!(shell::SelectTab3, "select-tab"),
            act!(shell::SelectTab4, "select-tab"),
            act!(shell::SelectTab5, "select-tab"),
            act!(shell::SelectTab6, "select-tab"),
            act!(shell::SelectTab7, "select-tab"),
            act!(shell::SelectTab8, "select-tab"),
            act!(shell::SelectLastTab, "select-tab"),
        ],
    ),
    bound(
        TABS,
        Text::Key("keymap-move-tab"),
        "Shell",
        &["ctrl-shift-pageup", "ctrl-shift-pagedown"],
        &[
            act!(shell::MoveTabLeft, "move-tab-left"),
            act!(shell::MoveTabRight, "move-tab-right"),
        ],
    ),
    bound(
        TABS,
        Text::Key("keymap-pin-tab"),
        "Shell && !Terminal && !TextInput",
        &["alt-p"],
        &[act!(shell::TogglePin, "pin-tab")],
    ),
    bound(
        TABS,
        Text::Key("keymap-split"),
        // the Canvas tab duplicates frames with Ctrl+D, as design tools do
        "Shell && !Terminal && !Canvas",
        &["ctrl-d", "ctrl-shift-d"],
        &[
            act!(shell::SplitRight, "split-right"),
            act!(shell::SplitDown, "split-down"),
        ],
    ),
    bound(
        TABS,
        Text::Key("keymap-focus-pane"),
        NOT_TERMINAL,
        &[
            "ctrl-alt-left",
            "ctrl-alt-right",
            "ctrl-alt-up",
            "ctrl-alt-down",
        ],
        &[
            act!(shell::FocusPrevPane, "focus-prev-pane"),
            act!(shell::FocusNextPane, "focus-next-pane"),
            act!(shell::FocusPrevPane, "focus-prev-pane"),
            act!(shell::FocusNextPane, "focus-next-pane"),
        ],
    ),
    bound(
        TABS,
        Text::Key("keymap-swap-pane"),
        NOT_TERMINAL,
        &[
            "ctrl-alt-shift-left",
            "ctrl-alt-shift-right",
            "ctrl-alt-shift-up",
            "ctrl-alt-shift-down",
        ],
        &[act!(shell::SwapPanes, "swap-panes")],
    ),
    bound(
        TERMINAL,
        Text::Key("keymap-toggle-dock"),
        NOT_TERMINAL,
        &["ctrl-j"],
        &[act!(shell::ToggleDock, "toggle-dock")],
    ),
    bound(
        TERMINAL,
        Text::Key("keymap-toggle-dock"),
        "Shell",
        &["ctrl-`"],
        &[act!(shell::ToggleDock, "toggle-dock")],
    ),
    bound(
        TERMINAL,
        Text::Key("keymap-new-terminal"),
        "Shell",
        &["ctrl-shift-t", "ctrl-shift-`"],
        &[act!(shell::NewTerminal, "new-terminal")],
    ),
    shown(
        TERMINAL,
        Text::Key("keymap-terminal-find"),
        &["ctrl-shift-f"],
    ),
    bound(
        TERMINAL,
        Text::Key("keymap-new-browser-tab"),
        "Shell",
        &["ctrl-shift-b"],
        &[act!(shell::NewBrowserTab, "new-browser")],
    ),
    // A browser tab keeps these for the page's own zoom.
    bound(
        SCREEN,
        Text::Key("keymap-zoom"),
        "Shell && !Terminal && !Browser",
        &["ctrl-=", "ctrl-+", "ctrl--", "ctrl-0"],
        &[
            act!(shell::ZoomIn, "zoom-in"),
            act!(shell::ZoomIn, "zoom-in"),
            act!(shell::ZoomOut, "zoom-out"),
            act!(shell::ZoomReset, "zoom-reset"),
        ],
    ),
    // Works from a terminal too: hiding the screen can't wait for a click elsewhere.
    bound(
        SCREEN,
        Text::Key("keymap-redacted"),
        "Shell",
        &["ctrl-shift-h"],
        &[act!(shell::ToggleRedacted, "toggle-redacted")],
    ),
    shown(PALETTE, Text::Key("keymap-palette-row-actions"), &["right"]),
    shown(PALETTE, Text::Key("keymap-palette-back"), &["left"]),
    bound(
        PALETTE,
        Text::Key("keymap-palette-mark"),
        "Palette",
        &["space"],
        &[local!(palette::MarkRow)],
    ),
    bound(
        PALETTE,
        Text::Key("keymap-palette-pin"),
        "Palette",
        &["alt-p"],
        &[local!(palette::TogglePin)],
    ),
    bound(
        PALETTE,
        Text::Key("keymap-palette-move-pin"),
        "Palette",
        &["alt-shift-up", "alt-shift-down"],
        &[local!(palette::PinUp), local!(palette::PinDown)],
    ),
    shown(PALETTE, Text::Key("keymap-palette-filter"), &["tab"]),
    shown(PALETTE, Text::Key("keymap-palette-ask"), &["ctrl-enter"]),
    shown_act(
        COMPOSER,
        Text::Key("keymap-composer-send"),
        &["enter"],
        &[by_view("send")],
    ),
    shown(
        COMPOSER,
        Text::Key("keymap-composer-new-line"),
        &["shift-enter"],
    ),
    shown_act(
        COMPOSER,
        Text::Key("keymap-composer-interrupt"),
        &["ctrl-enter"],
        &[by_view("send-now")],
    ),
    shown_act(
        COMPOSER,
        Text::Key("keymap-composer-stop"),
        &["escape"],
        &[by_view("stop")],
    ),
    shown(COMPOSER, Text::Key("keymap-composer-history"), &["up"]),
    shown(COMPOSER, Text::Key("keymap-composer-bar"), &["tab"]),
    shown(
        COMPOSER,
        Text::Key("keymap-composer-save-prompt"),
        &["ctrl-s"],
    ),
    shown(
        CHANGES,
        Text::Key("keymap-changes-next-prev"),
        &["down", "up"],
    ),
    shown(
        CHANGES,
        Text::Key("keymap-changes-first-last"),
        &["home", "end"],
    ),
    shown_act(
        CHANGES,
        Text::Key("keymap-changes-keep"),
        &["enter"],
        &[by_view("keep-diff")],
    ),
    shown(
        GITHUB,
        Text::Key("keymap-github-next-prev"),
        &["j", "k", "down", "up"],
    ),
    shown(
        GITHUB,
        Text::Key("keymap-github-sheet"),
        &["enter", "escape"],
    ),
    shown_act(
        GITHUB,
        Text::Key("keymap-github-approve"),
        &["a"],
        &[by_view("approve-pull")],
    ),
    shown_act(
        GITHUB,
        Text::Key("keymap-github-comment"),
        &["c"],
        &[by_view("comment-pull")],
    ),
    shown_act(
        GITHUB,
        Text::Key("keymap-github-review"),
        &["r"],
        &[by_view("review-pull")],
    ),
    shown_act(
        GITHUB,
        Text::Key("keymap-github-catch-up"),
        &["u"],
        &[by_view("catch-up")],
    ),
    shown_act(
        GITHUB,
        Text::Key("keymap-github-summarize"),
        &["s"],
        &[by_view("summarize")],
    ),
    shown(GITHUB, Text::Key("keymap-github-details"), &["d"]),
    shown(GITHUB, Text::Key("keymap-github-open"), &["o"]),
    shown(
        GITHUB,
        Text::Key("keymap-github-pilot-answer"),
        &["1", "2", "3", "4"],
    ),
    shown(GITHUB, Text::Key("keymap-github-pilot-other"), &["e"]),
    shown(GITHUB, Text::Key("keymap-github-pilot-done"), &["y"]),
    shown(
        AUTOMATIONS,
        Text::Key("keymap-automations-next-prev"),
        &["down", "up"],
    ),
    shown(
        AUTOMATIONS,
        Text::Key("keymap-automations-open"),
        &["enter"],
    ),
    shown(AUTOMATIONS, Text::Key("keymap-automations-new"), &["n"]),
    shown(AUTOMATIONS, Text::Key("keymap-automations-edit"), &["e"]),
    shown(
        AUTOMATIONS,
        Text::Key("keymap-automations-switch"),
        &["space"],
    ),
    shown(AUTOMATIONS, Text::Key("keymap-automations-run"), &["r"]),
    shown(
        AUTOMATIONS,
        Text::Key("keymap-automations-save"),
        &["ctrl-enter"],
    ),
];

/// Binds every row with a context.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys(bindings());
}

fn bindings() -> Vec<KeyBinding> {
    let mut out = Vec::new();
    for sc in SHORTCUTS.iter().filter(|sc| !sc.context.is_empty()) {
        for (i, keys) in sc.keys.iter().enumerate() {
            let b = sc.binds[if sc.binds.len() == 1 { 0 } else { i }];
            let make = b.make.expect("a bound row makes its bindings");
            out.push(bind(keys, make, sc.context));
        }
    }
    out
}

/// The id in `crate::actions` of the action a key ran, from the name of the
/// gpui action its binding dispatched. None for a local key.
pub fn action_of(gpui_name: &str) -> Option<&'static str> {
    static NAMES: std::sync::OnceLock<std::collections::HashMap<&'static str, &'static str>> =
        std::sync::OnceLock::new();
    NAMES
        .get_or_init(|| {
            let mut names = std::collections::HashMap::new();
            for sc in SHORTCUTS.iter().filter(|sc| !sc.context.is_empty()) {
                for (i, keys) in sc.keys.iter().enumerate() {
                    let b = sc.binds[if sc.binds.len() == 1 { 0 } else { i }];
                    if let (Some(make), Some(action)) = (b.make, b.action) {
                        names.insert(bind(keys, make, sc.context).action().name(), action);
                    }
                }
            }
            names
        })
        .get(gpui_name)
        .copied()
}

/// A binding for this platform; see `platform::keystroke`. The Cmd chords it
/// makes on macOS work over the terminal too, all but Cmd+F, which finds in
/// the terminal there; Cmd+[ and Cmd+] leave a browser tab its own back and
/// forward.
fn bind(keys: &str, make: Make, context: &str) -> KeyBinding {
    let keys = platform::keystroke(keys);
    let context = match keys.as_str() {
        "cmd-[" | "cmd-]" => format!("{} && !Browser", context.replace(" && !Terminal", "")),
        k if k.starts_with("cmd-") && k != "cmd-f" => context.replace(" && !Terminal", ""),
        _ => context.to_string(),
    };
    make(platform::static_keys(&keys), Some(&context))
}

/// A line of the cheat sheet: rows of a group with the same label, merged.
pub struct Line {
    pub group: Text,
    pub label: Text,
    pub keys: Vec<&'static str>,
}

/// The cheat sheet, in the table's order.
pub fn sheet() -> Vec<Line> {
    let mut out: Vec<Line> = Vec::new();
    for sc in SHORTCUTS {
        match out
            .iter_mut()
            .find(|l| l.group == sc.group && l.label == sc.label)
        {
            Some(line) => line.keys.extend(sc.keys),
            None => out.push(Line {
                group: sc.group,
                label: sc.label,
                keys: sc.keys.to_vec(),
            }),
        }
    }
    out
}

/// The keys as the Windows and Linux UI writes them, one string per choice:
/// "Ctrl+Shift+T". Nine numbered keys read "Ctrl+1 … Ctrl+9" and the four
/// arrows "Ctrl+Alt+Arrows". `arrows` writes ↑ for Up and so on.
pub fn key_labels(keys: &[&str], arrows: bool) -> Vec<String> {
    let split: Vec<(&str, &str)> = keys.iter().map(|k| split_mods(k)).collect();
    let same_mods = |n: usize| split.len() == n && split.iter().all(|(m, _)| *m == split[0].0);
    let mods = split.first().map_or("", |(m, _)| *m);
    let digits: Vec<String> = (1..=9).map(|d| d.to_string()).collect();
    if same_mods(9)
        && split
            .iter()
            .map(|(_, k)| *k)
            .eq(digits.iter().map(String::as_str))
    {
        return vec![format!(
            "{} … {}",
            label(mods, "1", arrows),
            label(mods, "9", arrows)
        )];
    }
    if same_mods(4) && split.iter().map(|(_, k)| *k).eq(ARROWS) {
        return vec![label(mods, "arrows", arrows)];
    }
    split.iter().map(|(m, k)| label(m, k, arrows)).collect()
}

/// The first key the window binds to `action`, as the palette's key caps:
/// `["Ctrl", "⇧", "T"]`. `None` when no key runs it.
pub fn caps_for(action: &str) -> Option<Vec<&'static str>> {
    let keys = *rows_for(action)
        .find(|(sc, _)| !sc.context.is_empty())?
        .1
        .first()?;
    let (mods, key) = split_mods(keys);
    let mut caps: Vec<&'static str> = mods
        .split('-')
        .filter(|m| !m.is_empty())
        .map(|m| match m {
            "ctrl" => "Ctrl",
            "alt" => "Alt",
            "shift" => "⇧",
            _ => "Cmd",
        })
        .collect();
    caps.push(platform::static_keys(&label("", key, true)));
    Some(caps)
}

/// The rows with a key that runs `action`, each with those keys. A row of
/// one bind runs it with every key; otherwise each key has its own.
fn rows_for(action: &str) -> impl Iterator<Item = (&'static Shortcut, Vec<&'static str>)> + '_ {
    SHORTCUTS.iter().filter_map(move |sc| {
        let keys: Vec<&'static str> = if sc.binds.len() == 1 {
            if sc.binds[0].action != Some(action) {
                return None;
            }
            sc.keys.to_vec()
        } else {
            sc.binds
                .iter()
                .zip(sc.keys)
                .filter(|(b, _)| b.action == Some(action))
                .map(|(_, k)| *k)
                .collect()
        };
        (!keys.is_empty()).then_some((sc, keys))
    })
}

/// The keys that run `action`, as docs/shortcuts.md writes them: the
/// window's keys, then a view's own keys with where they work.
#[cfg(test)]
pub fn doc_keys(action: &str) -> Option<String> {
    let mut window = Vec::new();
    let mut views = Vec::new();
    for (sc, keys) in rows_for(action) {
        let keys = key_labels(&keys, false)
            .iter()
            .map(|choice| {
                choice
                    .split(" … ")
                    .map(code)
                    .collect::<Vec<_>>()
                    .join(" … ")
            })
            .collect::<Vec<_>>()
            .join(" / ");
        if sc.context.is_empty() {
            // A view's group is where its keys work: "In the composer".
            let place = sc.group.english().replacen("In ", "in ", 1);
            views.push(format!("{keys} {place}"));
        } else {
            window.push(keys);
        }
    }
    window.extend(views);
    (!window.is_empty()).then(|| window.join(" / "))
}

/// Markdown code, with room for a backtick in it.
#[cfg(test)]
fn code(s: &str) -> String {
    if s.contains('`') {
        format!("`` {s} ``")
    } else {
        format!("`{s}`")
    }
}

/// "ctrl-shift-t" as ("ctrl-shift-", "t"); "ctrl--" as ("ctrl-", "-").
fn split_mods(keys: &str) -> (&str, &str) {
    let mut at = 0;
    while let Some(m) = ["ctrl-", "alt-", "shift-", "cmd-"]
        .iter()
        .find(|m| keys[at..].starts_with(**m) && keys.len() > at + m.len())
    {
        at += m.len();
    }
    keys.split_at(at)
}

fn label(mods: &str, key: &str, arrows: bool) -> String {
    let mut out = String::new();
    for m in mods.split('-').filter(|m| !m.is_empty()) {
        out.push_str(match m {
            "ctrl" => "Ctrl+",
            "alt" => "Alt+",
            "shift" => "Shift+",
            _ => "Cmd+",
        });
    }
    let key: String = match (key, arrows) {
        ("up", true) => "↑".into(),
        ("down", true) => "↓".into(),
        ("left", true) => "←".into(),
        ("right", true) => "→".into(),
        ("up", false) => "Up".into(),
        ("down", false) => "Down".into(),
        ("left", false) => "Left".into(),
        ("right", false) => "Right".into(),
        ("arrows", _) => "Arrows".into(),
        ("pageup", _) => "PgUp".into(),
        ("pagedown", _) => "PgDn".into(),
        ("escape", _) => "Esc".into(),
        (k, _) => {
            let mut c = k.chars();
            c.next()
                .map(|f| f.to_uppercase().chain(c).collect())
                .unwrap_or_default()
        }
    };
    out.push_str(&key);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn a_key_names_the_action_it_ran() {
        use gpui::Action;
        assert_eq!(action_of(shell::QuickSwitch.name()), Some("open-palette"));
        assert_eq!(action_of("no::SuchAction"), None);
    }

    /// The table in docs/shortcuts.md, between its markers.
    fn doc_section() -> String {
        let mut out = String::from(DOC_BEGIN);
        out.push('\n');
        let mut group = None;
        for line in sheet() {
            // The docs stay English, whatever language the tests run in.
            if group != Some(line.group) {
                group = Some(line.group);
                let group = line.group.english();
                out.push_str(&format!(
                    "\n**{group}**\n\n| Keys | What they do |\n| -- | -- |\n"
                ));
            }
            let keys: Vec<String> = key_labels(&line.keys, false)
                .iter()
                .map(|choice| {
                    choice
                        .split(" … ")
                        .map(code)
                        .collect::<Vec<_>>()
                        .join(" … ")
                })
                .collect();
            out.push_str(&format!(
                "| {} | {} |\n",
                keys.join(" / "),
                line.label.english()
            ));
        }
        out.push('\n');
        out.push_str(DOC_END);
        out
    }

    const DOC_BEGIN: &str = "<!-- shortcuts: begin; written from src/keymap.rs -->";
    const DOC_END: &str = "<!-- shortcuts: end -->";

    /// A key gpui cannot read would panic at start.
    #[test]
    fn every_binding_parses() {
        let n: usize = SHORTCUTS
            .iter()
            .filter(|sc| !sc.context.is_empty())
            .map(|sc| sc.keys.len())
            .sum();
        assert_eq!(bindings().len(), n);
    }

    #[test]
    fn every_bound_row_has_an_action_per_key() {
        for sc in SHORTCUTS {
            if sc.context.is_empty() {
                assert!(sc.binds.iter().all(|b| b.make.is_none()), "{}", sc.label);
                assert!(sc.binds.len() <= 1, "{}", sc.label);
            } else {
                assert!(
                    sc.binds.len() == 1 || sc.binds.len() == sc.keys.len(),
                    "{}",
                    sc.label
                );
                assert!(sc.binds.iter().all(|b| b.make.is_some()), "{}", sc.label);
            }
        }
    }

    #[test]
    fn no_key_is_bound_twice_in_one_context() {
        let mut seen = HashMap::new();
        for sc in SHORTCUTS.iter().filter(|sc| !sc.context.is_empty()) {
            for k in sc.keys {
                if let Some(other) = seen.insert((*k, sc.context), sc.label) {
                    assert_eq!(other, sc.label, "{k} in {}", sc.context);
                }
            }
        }
    }

    /// The palette sits in the window: a key it binds that the window binds
    /// too must not do something else there.
    #[test]
    fn the_palette_gives_no_window_key_another_meaning() {
        let window: HashMap<&str, Text> = SHORTCUTS
            .iter()
            .filter(|sc| sc.context.starts_with("Shell"))
            .flat_map(|sc| sc.keys.iter().map(move |k| (*k, sc.label)))
            .collect();
        for sc in SHORTCUTS.iter().filter(|sc| sc.context == "Palette") {
            for k in sc.keys {
                let pins = sc.label.english().contains("Pin")
                    && window.get(k).is_some_and(|l| l.english().contains("Pin"));
                assert!(
                    !window.contains_key(k) || pins,
                    "{k} is “{}” in the palette but “{}” in the window",
                    sc.label,
                    window[k]
                );
            }
        }
    }

    fn is_local(sc: &Shortcut) -> bool {
        sc.binds.iter().all(|b| b.action.is_none())
    }

    #[test]
    fn every_bound_row_runs_listed_actions() {
        // The palette's own rows act on its selected row.
        let window_rows = SHORTCUTS
            .iter()
            .filter(|sc| !sc.context.is_empty() && sc.context != "Palette");
        for sc in window_rows {
            for b in sc.binds {
                let Some(name) = b.action else {
                    panic!("“{}” runs no action of the list", sc.label.english());
                };
                assert!(
                    crate::actions::find(name).is_some(),
                    "“{}” runs `{name}`, which is not in crate::actions",
                    sc.label.english()
                );
            }
        }
    }

    /// Only the palette binds keys of its own, for its selected row; every
    /// other bound key runs an action of the list.
    #[test]
    fn every_row_is_local_or_names_its_actions() {
        for sc in SHORTCUTS {
            let named = sc.binds.iter().filter(|b| b.action.is_some()).count();
            assert!(
                named == 0 || named == sc.binds.len(),
                "“{}” names an action for some keys only",
                sc.label.english()
            );
            if is_local(sc) && !sc.context.is_empty() {
                assert_eq!(
                    sc.context,
                    "Palette",
                    "“{}” is local but bound outside its own view; name its action",
                    sc.label.english()
                );
            }
        }
    }

    #[test]
    fn the_view_keys_that_act_name_their_actions() {
        for (label, action) in [
            ("keymap-composer-send", "send"),
            ("keymap-composer-interrupt", "send-now"),
            ("keymap-composer-stop", "stop"),
            ("keymap-changes-keep", "keep-diff"),
            ("keymap-github-approve", "approve-pull"),
            ("keymap-github-comment", "comment-pull"),
            ("keymap-github-review", "review-pull"),
            ("keymap-github-catch-up", "catch-up"),
            ("keymap-github-summarize", "summarize"),
        ] {
            let sc = SHORTCUTS
                .iter()
                .find(|sc| sc.label == Text::Key(label))
                .unwrap_or_else(|| panic!("no row {label}"));
            let names: Vec<_> = sc.binds.iter().map(|b| b.action).collect();
            assert_eq!(names, [Some(action)], "{label}");
        }
    }

    #[test]
    fn keys_read_as_the_ui_writes_them() {
        assert_eq!(key_labels(&["ctrl-shift-t"], true), ["Ctrl+Shift+T"]);
        assert_eq!(
            key_labels(&["ctrl--", "ctrl-+"], true),
            ["Ctrl+-", "Ctrl++"]
        );
        assert_eq!(key_labels(&["alt-up"], true), ["Alt+↑"]);
        assert_eq!(key_labels(&["alt-up"], false), ["Alt+Up"]);
        assert_eq!(key_labels(&["ctrl-pagedown"], false), ["Ctrl+PgDn"]);
        assert_eq!(key_labels(&["escape", "j"], false), ["Esc", "J"]);
        let tabs = &SHORTCUTS
            .iter()
            .find(|s| s.label == Text::Key("keymap-go-to-tab"))
            .unwrap()
            .keys;
        assert_eq!(key_labels(tabs, true), ["Ctrl+1 … Ctrl+9"]);
        assert_eq!(
            key_labels(
                &[
                    "ctrl-alt-left",
                    "ctrl-alt-right",
                    "ctrl-alt-up",
                    "ctrl-alt-down"
                ],
                true
            ),
            ["Ctrl+Alt+Arrows"]
        );
    }

    #[test]
    fn the_dock_merges_into_one_line() {
        let dock = sheet()
            .into_iter()
            .find(|l| l.label == Text::Key("keymap-toggle-dock"))
            .unwrap();
        assert_eq!(dock.keys, ["ctrl-j", "ctrl-`"]);
    }

    /// Run with `ARAKUN_BLESS=1` to write the table into the docs.
    #[test]
    fn the_docs_list_every_shortcut() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/shortcuts.md");
        // A Windows checkout has CRLF (Git's core.autocrlf); the section is LF.
        let doc = std::fs::read_to_string(&path)
            .unwrap()
            .replace("\r\n", "\n");
        let start = doc
            .find(DOC_BEGIN)
            .expect("docs/shortcuts.md has no shortcuts: begin marker");
        let end = doc[start..]
            .find(DOC_END)
            .expect("docs/shortcuts.md has no shortcuts: end marker")
            + start
            + DOC_END.len();
        let want = doc_section();
        if doc[start..end] == want {
            return;
        }
        if crate::env_flag::on("ARAKUN_BLESS") {
            std::fs::write(&path, format!("{}{want}{}", &doc[..start], &doc[end..])).unwrap();
            return;
        }
        panic!(
            "the shortcuts in docs/shortcuts.md are not the table in src/keymap.rs; \
             write them with `ARAKUN_BLESS=1 cargo test --no-default-features keymap`"
        );
    }
}
