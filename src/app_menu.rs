//! The macOS menu bar: the app menu (Settings, Services, Hide, Quit), the
//! shell's main commands, Edit, Window, and Help with Send Feedback. macOS
//! shows each item's shortcut from the bindings in main.rs and input.rs, and
//! Cmd+Q, Cmd+H and Cmd+M only exist through it. Ctrl+Cmd+F, the older full
//! screen chord, is bound here too, so it works over the terminal.

use gpui::{App, KeyBinding, Menu, MenuItem, OsAction, SystemMenuType};

use crate::actions::Act;
use crate::actions::{run_app_act, run_window_act};
use crate::{input, shell, t};

gpui::actions!(
    app_menu,
    [
        Quit,
        Hide,
        HideOthers,
        ShowAll,
        Minimize,
        Zoom,
        ToggleFullScreen
    ]
);

pub fn install(cx: &mut App) {
    if !cfg!(target_os = "macos") {
        return;
    }
    cx.bind_keys([
        KeyBinding::new("cmd-q", Quit, None),
        KeyBinding::new("cmd-h", Hide, None),
        KeyBinding::new("alt-cmd-h", HideOthers, None),
        KeyBinding::new("cmd-m", Minimize, None),
        KeyBinding::new("ctrl-cmd-f", ToggleFullScreen, None),
    ]);
    // These run with no window open too, so they take the list's app and
    // window actions without going through a window's `Shell`.
    cx.on_action(|_: &Quit, cx| run_app_act(&Act::Quit, cx));
    cx.on_action(|_: &Hide, cx| run_app_act(&Act::Hide, cx));
    cx.on_action(|_: &HideOthers, cx| run_app_act(&Act::HideOthers, cx));
    // The list has no "show all": it undoes Hide Others, which only macOS has.
    #[cfg(target_os = "macos")]
    cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
    cx.on_action(|_: &Minimize, cx| on_active_window(cx, Act::MinimizeWindow));
    cx.on_action(|_: &Zoom, cx| on_active_window(cx, Act::MaximizeWindow));
    cx.on_action(|_: &ToggleFullScreen, cx| on_active_window(cx, Act::FullScreen));
    cx.set_menus([
        Menu {
            name: "Arakun".into(),
            items: vec![
                MenuItem::action(t!("app-menu-settings"), shell::OpenSettings),
                MenuItem::separator(),
                MenuItem::os_submenu(t!("app-menu-services"), SystemMenuType::Services),
                MenuItem::separator(),
                MenuItem::action(t!("app-menu-hide"), Hide),
                MenuItem::action(t!("app-menu-hide-others"), HideOthers),
                MenuItem::action(t!("app-menu-show-all"), ShowAll),
                MenuItem::separator(),
                MenuItem::action(t!("app-menu-quit"), Quit),
            ],
            disabled: false,
        },
        Menu {
            name: t!("app-menu-file"),
            items: vec![
                MenuItem::action(t!("app-menu-new-session"), shell::NewSession),
                MenuItem::action(t!("app-menu-new-chat"), shell::NewChat),
                MenuItem::action(t!("app-menu-new-terminal"), shell::NewTerminal),
                MenuItem::action(t!("app-menu-new-browser-tab"), shell::NewBrowserTab),
                MenuItem::separator(),
                MenuItem::action(t!("app-menu-add-project"), shell::AddProject),
                MenuItem::action(t!("app-menu-new-environment"), shell::NewEnvironment),
                MenuItem::action(
                    t!("app-menu-new-environment-with-options"),
                    shell::NewEnvironmentWithOptions,
                ),
                MenuItem::separator(),
                MenuItem::action(t!("app-menu-close-tab"), shell::CloseTab),
                MenuItem::action(t!("app-menu-reopen-closed-tab"), shell::ReopenClosedTab),
            ],
            disabled: false,
        },
        // Named "Edit" so macOS adds its own items (Emoji & Symbols, AutoFill,
        // Dictation). The items act on text fields; elsewhere they are greyed out,
        // and the terminal and browser keep their own Cmd+C and Cmd+V.
        Menu {
            // l10n: macOS finds its Edit menu by this English name.
            name: "Edit".into(),
            items: vec![
                MenuItem::os_action(t!("app-menu-cut"), input::Cut, OsAction::Cut),
                MenuItem::os_action(t!("app-menu-copy"), input::Copy, OsAction::Copy),
                MenuItem::os_action(t!("app-menu-paste"), input::Paste, OsAction::Paste),
                MenuItem::os_action(
                    t!("app-menu-select-all"),
                    input::SelectAll,
                    OsAction::SelectAll,
                ),
            ],
            disabled: false,
        },
        Menu {
            name: t!("app-menu-view"),
            items: vec![
                MenuItem::action(t!("app-menu-show-palette"), shell::QuickSwitch),
                MenuItem::separator(),
                MenuItem::action(t!("app-menu-toggle-sidebar"), shell::ToggleSidebar),
                MenuItem::action(t!("app-menu-customize"), shell::OpenCustomize),
                MenuItem::action(t!("app-menu-customize-sidebar"), shell::CustomizeSidebar),
                MenuItem::action(t!("app-menu-toggle-workspace-panel"), shell::TogglePanel),
                MenuItem::action(t!("app-menu-toggle-session-tab"), shell::ToggleSubagents),
                MenuItem::action(t!("app-menu-toggle-terminal"), shell::ToggleDock),
                MenuItem::separator(),
                MenuItem::action(t!("app-menu-zoom-in"), shell::ZoomIn),
                MenuItem::action(t!("app-menu-zoom-out"), shell::ZoomOut),
                MenuItem::action(t!("app-menu-actual-size"), shell::ZoomReset),
                // macOS adds Enter Full Screen here itself, on Globe+F.
            ],
            disabled: false,
        },
        Menu {
            // l10n: gpui makes the menu named "Window" the window list.
            name: "Window".into(),
            items: vec![
                MenuItem::action(t!("app-menu-minimize"), Minimize),
                MenuItem::action(t!("app-menu-zoom"), Zoom),
            ],
            disabled: false,
        },
        // Named "Help" so macOS adds its menu search to it.
        Menu {
            // l10n: macOS finds its Help menu by this English name.
            name: "Help".into(),
            items: vec![MenuItem::action(
                t!("app-menu-send-feedback"),
                shell::SendFeedback,
            )],
            disabled: false,
        },
    ]);
}

/// Runs window action `act` on the front window once the current update is
/// over. A key press or menu click reaches these actions while gpui is still
/// updating that window, and updating it again from here would fail without a
/// word. If the window closes before the deferred update runs, there is
/// nothing left to do, so that error is ignored.
fn on_active_window(cx: &mut App, act: Act) {
    if let Some(handle) = cx.active_window() {
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, _| run_window_act(&act, window));
        });
    }
}
