//! The Dynamic Island: a black shape that grows out of the top bezel, with the
//! raccoon as its face: a Wayland layer on Linux, a panel over the menu bar on
//! macOS (`island/mac.rs`), where it grows out of the notch or the screen's own
//! Dynamic Island when there is one (`island/edge.rs`). It shows what the agents of
//! every project do: asleep when nothing ran for a while, a dot per busy
//! session, a card when one finishes, needs an answer or fails, and the list
//! of them on hover. It runs in a process of its own (`island_host.rs`), which
//! the app (`shell/island.rs`) and headless agents feed; `examples/island_demo.rs`
//! drives the same view with made-up agents.

// The island needs a Wayland layer shell or macOS: elsewhere it builds but never runs.
#![cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    allow(dead_code, unused_imports)
)]

mod edge;
#[cfg(target_os = "macos")]
mod mac;
mod mute;
#[cfg(windows)]
mod win;

pub use edge::Edge;
pub use mute::{MuteFor, Muted, silences};

use std::collections::VecDeque;
use std::f32::consts::{FRAC_PI_2, PI, TAU};
use std::sync::atomic::{AtomicU8, AtomicU32, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use futures::StreamExt as _;
use gpui::{
    AnimationExt as _, App, Bounds, Context, DispatchPhase, Entity, EventEmitter, FontWeight, Hsla,
    IntoElement, MouseButton, MouseExitEvent, MouseMoveEvent, ParentElement as _, PathBuilder,
    PathStyle, Pixels, Point, Render, SharedString, Size, StrokeOptions, Styled as _, TextRun,
    TruncateFrom, Window, canvas, div, hsla, point, prelude::*, rgb, size,
};
use lyon_tessellation::{LineCap, LineJoin};

use serde::{Deserialize, Serialize};

use crate::mascot::{Mascot, Mood};
use crate::platform::LocalTime;
use crate::theme::{self, FontSans as _};

/// How much larger than its own measures the island is drawn, as an `f32`'s
/// bits: `IslandSize` on Windows. 0 is not set yet, and draws it as it is.
static ZOOM: AtomicU32 = AtomicU32::new(0);

fn zoom() -> f32 {
    match ZOOM.load(Ordering::Relaxed) {
        0 => 1.,
        bits => f32::from_bits(bits),
    }
}

/// The island's measures as the window's. Everything in this file is laid out
/// at the normal size and grows here, so no other `px` may be used.
fn px(v: f32) -> Pixels {
    gpui::px(v * zoom())
}

/// The window's pixels as the island's measures.
fn unpx(p: Pixels) -> f32 {
    p.as_f32() / zoom()
}

/// A raccoon `width` wide at the normal size. It is made at that width, which
/// decides its detail, so a larger island shows the same one.
fn raccoon(width: f32, cx: &mut Context<Mascot>) -> Mascot {
    let mut m = Mascot::new(width, cx).awake().color(gpui::white());
    m.set_width(width * zoom(), cx);
    m
}

/// Takes the size picked in Settings; returns whether it changed.
#[cfg(windows)]
fn follow_size() -> bool {
    let bits = crate::settings::island_size().zoom().to_bits();
    ZOOM.swap(bits, Ordering::Relaxed) != bits
}

/// The layer stays this big; only the shape inside moves, and the input
/// region follows it so clicks around it reach the windows below. On macOS
/// there is room for a camera cutout too: in the middle of a compact island,
/// and over an open one.
const WIN_W: f32 = if cfg!(target_os = "macos") {
    640.
} else {
    560.
};
/// Tall enough for the call card with the tallest alert card under it, and on
/// Windows for the longest list with a heading over every row.
const WIN_H: f32 = if cfg!(windows) {
    460.
} else if cfg!(target_os = "macos") {
    380.
} else {
    300.
};
/// The size the island's window asks for.
pub fn window_size() -> Size<Pixels> {
    size(px(WIN_W), px(WIN_H))
}
/// The concave fillets where the shape melts into the top edge.
const SHOULDER: f32 = 10.;
const SMALL_W: f32 = 30.;
/// The small raccoon's inset from the island's left edge, and the gap to
/// whatever shows right of it.
const FACE_X: f32 = 12.;
const FACE_GAP: f32 = 10.;
/// The room the raccoon takes beside a camera cutout, and the least the
/// island shows on each side of one.
const EAR: f32 = FACE_X + SMALL_W + FACE_X;
/// Where a compact island's content starts, past the raccoon.
const CONTENT_X: f32 = FACE_X + SMALL_W + FACE_GAP;
/// A compact island's inner padding on the right.
const PAD_R: f32 = 16.;
/// The working state's dots, and the "+n" after them for the rest.
const DOT: f32 = 7.;
const DOT_GAP: f32 = 6.;
const MORE_SIZE: f32 = 11.;
/// A Geist Mono glyph's advance, in ems.
const MONO_ADVANCE: f32 = 0.6;
/// Audio bars: each bar's width, the gap between them, their box's height,
/// and how many the recording wave has.
const BAR_W: f32 = 3.;
const BAR_GAP: f32 = 2.;
const BARS_H: f32 = 22.;
const REC_BARS: usize = 9;
const COMPACT_H: f32 = 32.;
const BIG_W: f32 = 46.;
const ROW_H: f32 = 34.;
/// A row's gap to the island's sides and, for the last, its bottom.
const ROW_INSET: f32 = 6.;
/// A list row's corners, but the bottom ones of the last row.
const ROW_RADIUS: f32 = 10.;
/// The white of a list row under the pointer.
const ROW_HOVER: f32 = 0.06;
const HEAD_H: f32 = 40.;
/// A project's name over its rows in the list.
const GROUP_H: f32 = 26.;
/// What a menu says under its rows, with the line over it.
const NOTE_H: f32 = 52.;
/// How long an open menu that came up under the pointer waits for it, and how
/// long before the pointer counts as on it: it was on what the menu came from.
#[cfg(windows)]
const MENU_WAITS: Duration = Duration::from_secs(4);
#[cfg(windows)]
const MENU_SETTLE: Duration = Duration::from_millis(600);
/// The most rows the list shows, and dots the working state does.
pub const MAX_ROWS: usize = 6;
const MAX_DOTS: usize = 6;
/// Nothing busy for this long and the raccoon falls asleep.
const SLEEP_AFTER: Duration = Duration::from_secs(120);
/// An alert left alone goes away after this long, plus time to read it.
const ALERT_FOR: Duration = Duration::from_secs(12);
/// A notice with nothing to open (no buttons) goes sooner.
const NOTICE_FOR: Duration = Duration::from_secs(5);
/// However long the text, no card stays longer than this on its own.
const ALERT_MAX: Duration = Duration::from_secs(25);
/// The card hangs this far under the island once it let go.
const CARD_GAP: f32 = 10.;
const CARD_W: f32 = 440.;
/// A short notice without buttons: a one-line pill.
const PILL_W: f32 = 330.;
const PILL_H: f32 = 54.;
const BADGE: f32 = 26.;
/// How long a new card ignores the pointer, which may be resting where it drops.
const CARD_SETTLE: Duration = Duration::from_millis(400);
/// A card's buttons' height.
const BUTTON_H: f32 = 28.;
/// A notice's picture, where the badge goes.
const AVATAR: f32 = 32.;
const TITLE_SIZE: f32 = 14.5;
const TITLE_LH: f32 = 19.;
const TITLE_LINES: usize = 2;
const BODY_SIZE: f32 = 12.5;
const BODY_LH: f32 = 17.;
const BODY_LINES: usize = 4;
/// A question's lines: it takes an answer only when all of it shows.
const QUESTION_LINES: usize = 8;
/// The box with a permission's command on its card.
const CODE_SIZE: f32 = 11.5;
const CODE_PAD: f32 = 9.;
const CODE_LINES: usize = 6;
/// A question's choices on its card.
const CHOICE_H: f32 = 32.;
const CHOICE_GAP: f32 = 4.;
/// The line the island is over a maximized window, and how long the pointer
/// rests there before it comes back: passing by must not call it out.
const LINE_W: f32 = 60.;
const LINE_H: f32 = 5.;
#[cfg(windows)]
const REST_FOR: Duration = Duration::from_millis(250);
/// From a card's text to what it asks about.
const ASK_GAP: f32 = 12.;
/// The fillets' radius where the card hangs from the island, at full join.
const NECK_R: f32 = 12.;
/// Long after a card's drip or melt has settled: where reduced motion draws it.
const SETTLED: f32 = 10.;
/// How long a card takes to melt back in; the next one drips after.
const MELT_FOR: f32 = 0.9;
/// How long a row has asked whether to stop its session before a click answers.
const STOP_AFTER: Duration = Duration::from_millis(400);
/// How long a card takes to grow for one more session, in seconds.
const GROW_FOR: f32 = 0.25;
/// How long a confirmation card is up before a click on "Approve" counts.
const ARM_AFTER: Duration = Duration::from_millis(1200);
/// How long the island stays open after the pointer leaves it. It should
/// close as the pointer goes; this much is left for SUPER P's overlay,
/// which takes the pointer the moment it opens, to freeze the screen first.
const LEAVE_GRACE: Duration = Duration::from_millis(150);
/// How often macOS is asked where the pointer is: while it is near the
/// island, and while it is not.
#[cfg(target_os = "macos")]
const POINTER_NEAR: Duration = Duration::from_millis(16);
#[cfg(target_os = "macos")]
const POINTER_FAR: Duration = Duration::from_millis(60);
#[cfg(target_os = "macos")]
const POINTER_STILL: Duration = Duration::from_millis(120);
#[cfg(target_os = "macos")]
const POINTER_IDLE: Duration = Duration::from_millis(180);
#[cfg(target_os = "macos")]
const POINTER_STILL_AFTER: Duration = Duration::from_secs(2);
#[cfg(target_os = "macos")]
const POINTER_IDLE_AFTER: Duration = Duration::from_secs(10);
/// How close to the island the pointer is "near".
#[cfg(target_os = "macos")]
const POINTER_MARGIN: f32 = 80.;
/// How often the island checks it is still on the right screen.
#[cfg(target_os = "macos")]
const SCREENS_EVERY: Duration = Duration::from_secs(2);

/// How often Windows is asked whether the pointer is still on the island,
/// while it is: GPUI never sends `MouseExitEvent` there.
#[cfg(windows)]
const POINTER_CHECK: Duration = Duration::from_millis(100);

/// How often a dragged island follows the pointer, and how far the pointer
/// goes before a press is a drag, in the screen's pixels.
#[cfg(windows)]
const DRAG_EVERY: Duration = Duration::from_millis(8);
#[cfg(windows)]
const DRAG_FROM: i32 = 6;
/// How often the island checks it is still where it belongs, since a screen may
/// have gone or the place been reset in Settings, and whether an app is full
/// screen there.
#[cfg(windows)]
const LOOK_EVERY: Duration = Duration::from_secs(1);

/// How long a hiding island stays out after the last thing that called it
/// out, so two calls in a row don't blink it.
const HIDE_AFTER: Duration = Duration::from_secs(2);
/// How long "Show the island" brings it out for.
pub const REVEAL_FOR: Duration = Duration::from_secs(8);

/// When the island is on screen: Settings › General › Dynamic Island.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Show {
    #[default]
    Always,
    /// Out while something needs the user, tucked into the top edge while
    /// every agent is idle or works without trouble.
    Attention,
    Off,
}

impl Show {
    pub const ALL: [Show; 3] = [Show::Always, Show::Attention, Show::Off];

    /// Its name in the state file.
    pub fn id(self) -> &'static str {
        match self {
            Show::Always => "always",
            Show::Attention => "attention",
            Show::Off => "off",
        }
    }

    /// `None` for a name this build doesn't know.
    pub fn from_id(id: &str) -> Option<Show> {
        Show::ALL.into_iter().find(|s| s.id() == id)
    }

    pub fn label(self) -> SharedString {
        match self {
            Show::Always => crate::t!("settings-island-always"),
            Show::Attention => crate::t!("settings-island-attention"),
            Show::Off => crate::t!("settings-island-off"),
        }
    }
}

/// The choice a host the app starts opens with (`island_host::link`), so
/// one that hides doesn't show until the first feed comes.
pub const SHOW_VAR: &str = "ARAKUN_ISLAND_SHOW";

/// What a new island shows by `SHOW_VAR`'s value; Always without it, as
/// for a host an agent started without the app.
fn starting_show(var: Option<&str>) -> Show {
    var.and_then(Show::from_id).unwrap_or_default()
}

static SHOW: AtomicU8 = AtomicU8::new(Show::Always as u8);

/// When the island shows (Settings › General, `island` in the state file).
pub fn show() -> Show {
    Show::ALL
        .into_iter()
        .find(|s| *s as u8 == SHOW.load(Ordering::Relaxed))
        .unwrap_or_default()
}

pub fn set_show(show: Show) {
    SHOW.store(show as u8, Ordering::Relaxed);
}

/// Whether the island runs at all, out or tucked away.
pub fn enabled() -> bool {
    show() != Show::Off
}

/// A session or dock program waits on the user or failed: amber or red.
pub fn needs_you(rows: &[Row]) -> bool {
    rows.iter()
        .any(|r| matches!(r.status, Status::Waiting | Status::Error))
}

/// Whether an island set to `Show::Attention` is out: while something calls
/// it out, and `HIDE_AFTER` past the last call.
#[derive(Default)]
struct Presence {
    calling: bool,
    /// When the last call ended, while nothing calls.
    quiet_since: Option<Instant>,
}

impl Presence {
    fn out(&mut self, show: Show, calling: bool, now: Instant) -> bool {
        if self.calling && !calling {
            self.quiet_since = Some(now);
        }
        self.calling = calling;
        match show {
            Show::Always => true,
            Show::Off => false,
            Show::Attention => calling || self.wait(now).is_some(),
        }
    }

    /// How long until the grace after the last call runs out.
    fn wait(&self, now: Instant) -> Option<Duration> {
        let since = self.quiet_since.filter(|_| !self.calling)?;
        HIDE_AFTER
            .checked_sub(now.saturating_duration_since(since))
            .filter(|d| !d.is_zero())
    }
}

/// The island needs a layer-shell window (Wayland; on X11 gpui would open a
/// normal one) or macOS, where it is a panel over the menu bar.
#[cfg(not(windows))]
pub fn supported(cx: &App) -> bool {
    cfg!(target_os = "macos") || cx.compositor_name() == "Wayland"
}

/// Call from `open_window`'s build closure, before `Island::new`: on macOS it
/// makes the new window the island's (`mac::adopt`) and reads the top edge of
/// its screen, which the island then takes its shape from.
pub fn adopt(window: &mut Window) {
    #[cfg(target_os = "macos")]
    {
        use raw_window_handle::{HasWindowHandle as _, RawWindowHandle};
        match window.window_handle().map(|h| h.as_raw()) {
            Ok(RawWindowHandle::AppKit(handle)) => {
                mac::adopt(handle.ns_view.as_ptr(), (WIN_W, WIN_H));
            }
            _ => eprintln!("arakun: island: no AppKit window to place"),
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = window;
}

/// The top edge of the screen the island opened on.
fn screen_edge() -> Edge {
    #[cfg(target_os = "macos")]
    return mac::edge();
    #[cfg(not(target_os = "macos"))]
    Edge::from_env().unwrap_or_default()
}

/// Brings the app with this process id to the front, where the island can
/// (macOS; on Linux the compositor is asked, see `island_host`). On Windows it
/// lets that app take the front itself, which only the program the user last
/// clicked may do or allow.
pub fn activate_app(pid: u32) {
    #[cfg(target_os = "macos")]
    mac::activate(pid);
    #[cfg(windows)]
    win::allow_front(pid);
    #[cfg(not(any(target_os = "macos", windows)))]
    let _ = pid;
}

/// On Windows the island is a topmost popup that clicks pass around (`top_center`).
#[cfg(windows)]
pub fn supported(_: &App) -> bool {
    true
}

/// The screen the island lives on: the widest landscape one, so a monitor
/// turned on its side isn't picked. `None` leaves it to the compositor. On
/// macOS `adopt` places the window itself.
#[cfg(target_os = "linux")]
pub fn landscape_display(cx: &gpui::App) -> Option<gpui::DisplayId> {
    let screens: Vec<_> = cx
        .displays()
        .iter()
        .map(|d| {
            (
                d.id(),
                d.bounds().origin.x.as_f32(),
                d.bounds().origin.y.as_f32(),
                d.bounds().size.width.as_f32(),
                d.bounds().size.height.as_f32(),
            )
        })
        .collect();
    // gpui reports a monitor turned on its side at its unrotated size; Hyprland knows the rotation.
    if let Some((x, y)) = hyprland_landscape()
        && let Some(&(id, ..)) = screens.iter().find(|s| s.1 == x && s.2 == y)
    {
        return Some(id);
    }
    pick_landscape(screens.iter().map(|&(id, _, _, w, h)| (id, w, h)))
}

#[cfg(not(target_os = "linux"))]
pub fn landscape_display(_cx: &gpui::App) -> Option<gpui::DisplayId> {
    None
}

/// Where the widest landscape monitor sits, by `hyprctl monitors -j`.
#[cfg(target_os = "linux")]
fn hyprland_landscape() -> Option<(f32, f32)> {
    std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE")?;
    let out = std::process::Command::new("hyprctl")
        .args(["monitors", "-j"])
        .output()
        .ok()?;
    let monitors: Vec<serde_json::Value> = serde_json::from_slice(&out.stdout).ok()?;
    hyprland_pick(&monitors)
}

#[cfg(any(target_os = "linux", test))]
fn hyprland_pick(monitors: &[serde_json::Value]) -> Option<(f32, f32)> {
    monitors
        .iter()
        .filter_map(|m| {
            let (w, h) = (m["width"].as_f64()?, m["height"].as_f64()?);
            let (w, h) = if m["transform"].as_i64().unwrap_or(0) % 2 == 1 {
                (h, w)
            } else {
                (w, h)
            };
            let (x, y) = (m["x"].as_f64()? as f32, m["y"].as_f64()? as f32);
            (w > h).then_some((w, x, y))
        })
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, x, y)| (x, y))
}

#[cfg(any(target_os = "linux", test))]
fn pick_landscape<I: Copy>(screens: impl Iterator<Item = (I, f32, f32)>) -> Option<I> {
    screens
        .filter(|&(_, w, h)| w > h)
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(id, _, _)| id)
}

/// The island's window: on top of everything, at the top edge, out of the
/// window list. `keys` lets a click give it the keyboard (the demo's keys);
/// without, it never takes focus.
pub fn window_options(keys: bool) -> gpui::WindowOptions {
    use gpui::{WindowBackgroundAppearance, WindowBounds, WindowOptions};
    #[cfg(windows)]
    follow_size();
    WindowOptions {
        titlebar: None,
        window_bounds: Some(WindowBounds::Windowed(Bounds {
            origin: point(px(0.), px(0.)),
            size: window_size(),
        })),
        app_id: Some("arakun-island".to_string()),
        focus: false,
        is_movable: false,
        is_resizable: false,
        window_background: WindowBackgroundAppearance::Transparent,
        // It never has the focus, and gpui would hold an unfocused window to 30 fps.
        inactive_frame_interval: None,
        kind: window_kind(keys),
        ..Default::default()
    }
}

#[cfg(target_os = "linux")]
fn window_kind(keys: bool) -> gpui::WindowKind {
    use gpui::layer_shell::*;
    gpui::WindowKind::LayerShell(LayerShellOptions {
        namespace: "arakun-island".to_string(),
        layer: Layer::Overlay,
        anchor: Anchor::TOP,
        exclusive_zone: None,
        margin: Some((px(0.), px(0.), px(0.), px(0.))),
        keyboard_interactivity: if keys {
            KeyboardInteractivity::OnDemand
        } else {
            KeyboardInteractivity::None
        },
        ..Default::default()
    })
}

/// Windows has no layer shell to anchor the island to the top edge: it is a
/// topmost window placed at the top center of the display's work area, so a
/// taskbar moved to the top stays visible. `None` without displays.
#[cfg(windows)]
pub fn top_center(cx: &App, display: Option<gpui::DisplayId>) -> Option<Bounds<Pixels>> {
    let screen = display
        .and_then(|id| cx.find_display(id))
        .or_else(|| cx.primary_display())?;
    let area = screen.visible_bounds();
    Some(Bounds {
        origin: point(area.center().x - px(WIN_W / 2.), area.origin.y),
        size: size(px(WIN_W), px(WIN_H)),
    })
}

/// macOS: a panel above the menu bar that doesn't activate the app; `adopt`
/// makes the rest of it. On Windows a topmost popup, placed by `top_center`.
/// Elsewhere `supported` says no and the island never opens, so this just has
/// to build.
#[cfg(not(target_os = "linux"))]
fn window_kind(_keys: bool) -> gpui::WindowKind {
    gpui::WindowKind::PopUp
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Sleeping,
    /// Awake, nothing busy: a turn ended less than `SLEEP_AFTER` ago.
    Idle,
    Working,
    /// Speaking and Listening are for the voice to come; only `arakun island` shows them.
    Speaking,
    Listening,
    Alert,
}

impl Phase {
    pub fn from_name(s: &str) -> Option<Phase> {
        Some(match s {
            "sleeping" => Phase::Sleeping,
            "idle" => Phase::Idle,
            "working" => Phase::Working,
            "speaking" => Phase::Speaking,
            "listening" => Phase::Listening,
            "alert" => Phase::Alert,
            _ => return None,
        })
    }
}

/// What the shape shows; hovering turns it into the list unless a card is out.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum View {
    Compact(Phase),
    /// Agents at work: the raccoon, this many dots and a "+n" this many
    /// characters long (0 for none).
    Busy(usize, usize),
    /// Recording at rest or at work: the raccoon and the green bars.
    Recording,
    /// With this many rows, and headings among them.
    List(usize, usize),
    /// A voice call: its phase and live captions.
    Call,
    /// The right-click menu, with this many entries, and whether a note is under them.
    Menu(usize, bool),
    /// Tucked into the top edge: nothing needs the user (`Show::Attention`).
    Hidden,
    /// Over a maximized window: a line in the color of what is most urgent.
    Line,
}

impl View {
    /// The view's size on `edge`. A camera cutout takes the middle of a
    /// compact island, so its two halves move apart; an open one starts under it.
    fn size(self, edge: Edge) -> (f32, f32) {
        if self == View::Hidden {
            return (0., 0.);
        }
        let (w, h) = self.base();
        let (cut_w, cut_h) = (edge.cut_w(), edge.cut_h());
        let (w, h) = if cut_w <= 0. {
            (w, h)
        } else if self.open() {
            (w.max(cut_w + 2. * EAR), cut_h + h)
        } else {
            (cut_w + 2. * self.ear(), h.max(cut_h))
        };
        (w.min(WIN_W - 2. * SHOULDER), h)
    }

    /// A list or a call: content in rows, which goes under a cutout whole.
    fn open(self) -> bool {
        matches!(self, View::List(..) | View::Call | View::Menu(..))
    }

    /// How wide a compact island is on each side of a cutout: the raccoon is
    /// on its left, what the view shows on its right, and both sides match.
    fn ear(self) -> f32 {
        let (w, _) = self.base();
        match self {
            View::Compact(Phase::Sleeping | Phase::Idle) => EAR,
            // A label after the raccoon and a wave at the far end.
            View::Compact(Phase::Speaking | Phase::Listening | Phase::Alert) => w / 2.,
            _ => (w - CONTENT_X + FACE_GAP).max(EAR),
        }
    }

    /// The size on a plain edge.
    fn base(self) -> (f32, f32) {
        match self {
            // At rest only the raccoon shows, so the island stays clear of the
            // window's tabs under it.
            View::Compact(Phase::Sleeping | Phase::Idle) => (FACE_X + SMALL_W + FACE_X, 30.),
            // Just wide enough for the raccoon and its dots.
            View::Busy(dots, more) => (CONTENT_X + dots_w(dots, more) + PAD_R, COMPACT_H),
            View::Recording => (CONTENT_X + bars_w(REC_BARS) + PAD_R, COMPACT_H),
            View::Compact(Phase::Working) => (150., COMPACT_H),
            View::Compact(_) => (330., 36.),
            View::List(n, heads) => (
                480.,
                HEAD_H + n as f32 * ROW_H + heads as f32 * GROUP_H + ROW_INSET,
            ),
            View::Call => (440., 104.),
            View::Menu(n, false) => (380., HEAD_H + n as f32 * ROW_H + ROW_INSET),
            View::Menu(n, true) => (480., HEAD_H + n as f32 * ROW_H + NOTE_H),
            View::Hidden => (0., 0.),
            View::Line => (LINE_W, LINE_H),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Working,
    Waiting,
    Error,
    /// Finished a turn a short while ago.
    Done,
}

impl Status {
    fn color(self) -> Hsla {
        match self {
            Status::Working => rgb(theme::SUCCESS).into(),
            Status::Waiting => rgb(theme::ATTENTION).into(),
            Status::Error => rgb(theme::ERROR).into(),
            Status::Done => hsla(0., 0., 1., 0.3),
        }
    }

    /// Busy, or waiting on the user: it keeps the island awake.
    pub fn active(self) -> bool {
        self != Status::Done
    }

    /// The list's order: what needs the user first.
    fn rank(self) -> u8 {
        match self {
            Status::Waiting => 0,
            Status::Error => 1,
            Status::Working => 2,
            Status::Done => 3,
        }
    }
}

/// One agent session, as the list shows it.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Row {
    /// The session id; what "View" and a click on the row open.
    pub key: SharedString,
    pub status: Status,
    pub model: SharedString,
    /// The session's name, listed instead of its model. Empty where the
    /// island names the model (Linux and macOS), and from an older app.
    #[serde(default, skip_serializing_if = "unnamed")]
    pub name: SharedString,
    /// The project it is in, by its name. Empty when the sender doesn't say.
    #[serde(default, skip_serializing_if = "unnamed")]
    pub project: SharedString,
    pub doing: SharedString,
    pub elapsed: SharedString,
    pub cost: SharedString,
    /// Unix seconds of its last activity.
    pub updated: u64,
    /// The app that lists it can stop what it does.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stops: bool,
}

fn unnamed(name: &SharedString) -> bool {
    name.is_empty()
}

impl Row {
    /// What the list calls it, and what it says beside that. The model of a
    /// session listed by its name shows while the pointer is on the row.
    fn words(&self, hovered: bool) -> (SharedString, SharedString) {
        if self.name.is_empty() {
            return (self.model.clone(), self.doing.clone());
        }
        let beside = match (hovered, self.doing.is_empty()) {
            (false, _) => self.doing.clone(),
            (true, true) => self.model.clone(),
            (true, false) => format!("{} · {}", self.model, self.doing).into(),
        };
        (self.name.clone(), beside)
    }
}

/// What the island shows of the agents, all projects at once.
#[derive(Clone, Default, PartialEq, Debug, Serialize, Deserialize)]
pub struct Feed {
    pub rows: Vec<Row>,
    /// What the sessions active today cost, e.g. "$2.87".
    pub today: Option<SharedString>,
    /// The session the user is looking at in a focused window: no alerts for it.
    pub viewing: Option<SharedString>,
    /// Whether the app reduces motion, by its setting or the system's. None
    /// with no app connected (or an older one): the island follows the system.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reduce_motion: Option<bool>,
    /// When the island is out, by the app's setting. None with no app
    /// connected (or an older one): it keeps the last it was told.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub show: Option<Show>,
}

/// Most relevant first: needs input, errors, working, then recently finished,
/// newest first within each.
pub fn sort_rows(rows: &mut [Row]) {
    rows.sort_by(|a, b| {
        a.status
            .rank()
            .cmp(&b.status.rank())
            .then(b.updated.cmp(&a.updated))
    });
}

/// How wide `dots` dots and a "+n" `more` characters long lay out.
fn dots_w(dots: usize, more: usize) -> f32 {
    let label = more as f32 * MORE_SIZE * MONO_ADVANCE;
    let items = dots + usize::from(more > 0);
    dots as f32 * DOT + label + items.saturating_sub(1) as f32 * DOT_GAP
}

/// How wide `n` audio bars lay out.
fn bars_w(n: usize) -> f32 {
    n as f32 * BAR_W + n.saturating_sub(1) as f32 * BAR_GAP
}

/// The working state's view for these rows.
fn busy(rows: &[Row]) -> View {
    let (dots, more) = dots(rows);
    let label = if more > 0 {
        format!("+{more}").len()
    } else {
        0
    };
    View::Busy(dots.len(), label)
}

/// The rows the list shows, in its order, each with the project's name over
/// it when it is the first of its project. On Windows the sessions of a
/// project go together, those of the most urgent one first; with one project
/// there is nothing to tell apart.
fn listed(rows: &[Row]) -> Vec<(&Row, Option<SharedString>)> {
    let shown = &rows[..rows.len().min(MAX_ROWS)];
    let mut projects: Vec<&SharedString> = Vec::new();
    for r in shown {
        if !projects.contains(&&r.project) {
            projects.push(&r.project);
        }
    }
    if !cfg!(windows) || projects.len() < 2 {
        return shown.iter().map(|r| (r, None)).collect();
    }
    // Those that say no project come last.
    projects.sort_by_key(|p| p.is_empty());
    let name = |p: &SharedString| match p.is_empty() {
        true => crate::t!("island-no-project"),
        false => p.clone(),
    };
    projects
        .into_iter()
        .flat_map(|p| {
            let of = shown.iter().filter(move |r| r.project == *p);
            of.enumerate()
                .map(move |(i, r)| (r, (i == 0).then(|| name(p))))
        })
        .collect()
}

/// The list's view for these rows.
fn list_view(rows: &[Row]) -> View {
    let all = listed(rows);
    View::List(
        all.len(),
        all.iter().filter(|(_, head)| head.is_some()).count(),
    )
}

/// Whether `view`'s content, drawn from `rows` now, still has the size the
/// view was made for. The dots and the list read the live feed, so a view kept
/// from before the feed changed would draw the new dots or rows in the old
/// room and spill out of it. Recording swaps the dots for its bars, which
/// need the recording view's width.
fn drawn_as(view: View, rows: &[Row], recording: bool) -> bool {
    let bars_fit = || view.base().0 >= View::Recording.base().0;
    match view {
        View::Busy(..) => busy(rows) == view && (!recording || bars_fit()),
        View::Compact(_) if recording => bars_fit(),
        View::List(..) => list_view(rows) == view,
        _ => true,
    }
}

/// The working state's dots, at most `MAX_DOTS`, and how many more there are.
pub fn dots(rows: &[Row]) -> (Vec<Status>, usize) {
    let active: Vec<Status> = rows
        .iter()
        .map(|r| r.status)
        .filter(|s| s.active())
        .collect();
    let more = active.len().saturating_sub(MAX_DOTS);
    (active.into_iter().take(MAX_DOTS).collect(), more)
}

/// The phase the agents call for; `quiet` is how long since one was last busy.
pub fn phase_for(rows: &[Row], alert: bool, quiet: Option<Duration>) -> Phase {
    if alert {
        Phase::Alert
    } else if rows.iter().any(|r| r.status.active()) {
        Phase::Working
    } else if quiet.is_some_and(|q| q < SLEEP_AFTER) {
        Phase::Idle
    } else {
        Phase::Sleeping
    }
}

/// "0:58", "12:41", "1:02:07".
pub fn fmt_elapsed(d: Duration) -> String {
    let s = d.as_secs();
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

/// `line` without a heading's marks; the `#` of `#41` stays.
pub fn unhead(line: &str) -> &str {
    let bare = line.trim_start_matches('#');
    if bare.starts_with(' ') {
        bare.trim_start()
    } else {
        line
    }
}

/// One line of text for a row: markdown markers off, spaces collapsed, cut at 120 chars.
pub fn one_line(text: &str) -> String {
    let line = text
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    let marks = ['>', '-', '*', ' '];
    let line = unhead(line.trim_start_matches(marks))
        .trim_start_matches(marks)
        .replace(['`', '*'], "");
    let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
    match line.char_indices().nth(120) {
        Some((i, _)) => format!("{}…", &line[..i]),
        None => line,
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlertKind {
    Finished,
    Input,
    Error,
    /// A headless agent's tool call waiting for "Approve" or "Deny"; it
    /// stays until answered.
    Confirm,
    /// Not about a session (a deploy, CI, a limit, a task…): a badge in the
    /// raccoon's place, and "View" only when `key` names something to open.
    Success,
    Warning,
    Failure,
    Info,
}

impl AlertKind {
    /// About an agent session, with the raccoon on the card.
    pub fn session(self) -> bool {
        matches!(
            self,
            AlertKind::Finished | AlertKind::Input | AlertKind::Error | AlertKind::Confirm
        )
    }

    /// It waits for the user, or failed: it goes before what only tells.
    fn needs_you(self) -> bool {
        matches!(
            self,
            AlertKind::Input | AlertKind::Confirm | AlertKind::Error
        )
    }

    /// The badge a notice shows in the raccoon's place.
    fn badge(self) -> Hsla {
        match self {
            AlertKind::Success => rgb(theme::SUCCESS).into(),
            AlertKind::Warning => rgb(theme::ATTENTION).into(),
            AlertKind::Failure => rgb(theme::ERROR).into(),
            _ => hsla(0., 0., 1., 0.7),
        }
    }
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Alert {
    /// The session it is about; empty for one sent by `arakun island alert`.
    pub key: SharedString,
    pub kind: AlertKind,
    pub title: SharedString,
    pub subtitle: SharedString,
    /// The request a `Confirm` answers.
    #[serde(default)]
    pub req: SharedString,
    /// A picture for a notice's badge (a sender's avatar): a file, empty for none.
    #[serde(default)]
    pub image: SharedString,
    /// The service a notice comes from (`github`): its logo marks the picture's
    /// corner, or takes the badge's place when there is no picture.
    #[serde(default)]
    pub brand: SharedString,
    /// What the app lets the card itself answer, for the request `req`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ask: Option<Ask>,
}

/// A request short enough to answer on its card.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ask {
    /// A permission: the whole command, file or address it is for.
    Permission(SharedString),
    /// A question with these choices, of which it takes one.
    Choices(Vec<SharedString>),
}

/// The answer to an [`Ask`].
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Answer {
    /// This one time.
    Allow,
    Reject,
    /// The choice at this place.
    Choice(usize),
}

impl Alert {
    /// "Later" and "View" (or "Deny" and "Approve"): a session's card always,
    /// a notice only when it names something to open.
    pub fn buttons(&self) -> bool {
        self.kind.session() || !self.key.is_empty()
    }

    /// Whether the card itself takes the answer. It stays until it has one.
    fn answerable(&self) -> bool {
        self.kind == AlertKind::Confirm || self.ask.is_some()
    }
}

/// The project of the session `key`, empty when its row doesn't say.
fn project_of<'a>(rows: &'a [Row], key: &str) -> &'a str {
    rows.iter()
        .find(|r| r.key.as_ref() == key)
        .map_or("", |r| r.project.as_ref())
}

/// Whether it is about a request that is open until the user answers it.
fn waits_for_answer(alert: &Alert) -> bool {
    matches!(alert.kind, AlertKind::Input | AlertKind::Confirm)
}

/// How long a card stays when left alone: its kind's time plus about a second
/// for every 15 words past the first 12, up to `ALERT_MAX`. A confirmation
/// waits for its answer.
pub fn alert_for(alert: &Alert) -> Option<Duration> {
    if alert.answerable() {
        return None;
    }
    let base = if alert.buttons() {
        ALERT_FOR
    } else {
        NOTICE_FOR
    };
    let words = alert.title.split_whitespace().count() + alert.subtitle.split_whitespace().count();
    let reading = Duration::from_secs_f32(words.saturating_sub(12) as f32 / 15.);
    Some((base + reading).min(ALERT_MAX))
}

/// Alerts waiting their turn; the front one shows, for `alert_for` while not hovered.
#[derive(Default)]
pub struct Alerts {
    /// Each with its number and when it came.
    queue: VecDeque<(u64, Alert, Instant)>,
    next: u64,
    since: Option<Instant>,
    /// Sessions that finished share one card, and what needs the user goes
    /// before them (Windows).
    gather: bool,
}

impl Alerts {
    /// A newer alert about the same session replaces the one waiting. `held`:
    /// the pointer is on the card out, which then stays in front.
    pub fn push(&mut self, alert: Alert, now: Instant, held: bool) {
        self.next += 1;
        let seq = self.next;
        let same = self
            .queue
            .iter()
            .position(|(_, a, _)| !a.key.is_empty() && a.key == alert.key);
        if self.gather {
            self.push_gathered(seq, alert, now, same, held);
            return;
        }
        match same {
            Some(0) => {
                self.queue[0] = (seq, alert, now);
                self.since = Some(now);
            }
            Some(i) => self.queue[i] = (seq, alert, now),
            None => self.queue.push_back((seq, alert, now)),
        }
        self.since.get_or_insert(now);
    }

    fn push_gathered(
        &mut self,
        seq: u64,
        alert: Alert,
        now: Instant,
        same: Option<usize>,
        held: bool,
    ) {
        if self.joins(&alert) {
            // On the card that is out, the newest gets its time to be read.
            if self.queue.front().is_some_and(|(_, a, _)| self.joins(a)) {
                self.since = Some(now);
            }
            if let Some(i) = same.filter(|i| self.joins(&self.queue[*i].1)) {
                self.queue[i] = (self.queue[i].0, alert, now);
                return;
            }
        }
        if let Some(i) = same {
            self.queue.remove(i);
            if i == 0 {
                self.since = None;
            }
        }
        let place = if alert.kind.needs_you() {
            let told = self.queue.iter().position(|(_, a, _)| !a.kind.needs_you());
            let first = usize::from(held && same != Some(0)).min(self.queue.len());
            told.unwrap_or(self.queue.len()).max(first)
        } else {
            self.queue.len()
        };
        self.queue.insert(place, (seq, alert, now));
        if place == 0 {
            self.since = Some(now);
        }
        self.since.get_or_insert(now);
    }

    /// Whether it shares its card with the others that finished.
    fn joins(&self, alert: &Alert) -> bool {
        self.gather && alert.kind == AlertKind::Finished && !alert.key.is_empty()
    }

    /// The alert showing, and a number that changes whenever another one does.
    pub fn front(&self) -> Option<(u64, &Alert)> {
        self.queue.front().map(|(seq, a, _)| (*seq, a))
    }

    /// The sessions on the front card, newest first, with when each came.
    /// Empty when the card is about one thing.
    fn together(&self) -> Vec<(&Alert, Instant)> {
        if !self.queue.front().is_some_and(|(_, a, _)| self.joins(a)) {
            return Vec::new();
        }
        let mut all: Vec<_> = self
            .queue
            .iter()
            .filter(|(_, a, _)| self.joins(a))
            .map(|(_, a, at)| (a, *at))
            .collect();
        if all.len() < 2 {
            return Vec::new();
        }
        all.sort_by_key(|(_, at)| std::cmp::Reverse(*at));
        all
    }

    /// The front card goes, with every session on it.
    pub fn dismiss(&mut self, now: Instant) {
        if self.together().is_empty() {
            self.queue.pop_front();
        } else {
            let mut queue = std::mem::take(&mut self.queue);
            queue.retain(|(_, a, _)| !self.joins(a));
            self.queue = queue;
        }
        self.since = (!self.queue.is_empty()).then_some(now);
    }

    pub fn retain(&mut self, now: Instant, keep: impl Fn(&Alert) -> bool) {
        let front = self.front().map(|(seq, a)| (seq, self.joins(a)));
        self.queue.retain(|(_, a, _)| keep(a));
        let Some((seq, true)) = front else {
            if self.front().map(|(seq, _)| seq) != front.map(|(seq, _)| seq) {
                self.since = (!self.queue.is_empty()).then_some(now);
            }
            return;
        };
        // One of several sessions on the card went: the card stays for the rest.
        if self.queue.front().is_some_and(|(_, a, _)| self.joins(a)) {
            self.queue[0].0 = seq;
        } else {
            self.since = (!self.queue.is_empty()).then_some(now);
        }
    }

    /// How long the front card stays: a second more for each session on it.
    fn stay(&self) -> Option<Duration> {
        let (_, front) = self.front()?;
        let more = self.together().len().saturating_sub(1) as u64;
        Some((alert_for(front)? + Duration::from_secs(more)).min(ALERT_MAX))
    }

    /// How long until the front alert times out, or `None` if no alert is timed.
    pub fn next_deadline(&self, now: Instant, hovered: bool) -> Option<Duration> {
        let stay = self.stay()?;
        if hovered {
            return Some(Duration::from_millis(500));
        }
        let elapsed = self
            .since
            .map_or(Duration::ZERO, |at| now.saturating_duration_since(at));
        Some(stay.saturating_sub(elapsed).max(Duration::from_millis(50)))
    }

    /// Times the front alert out; hovering holds it. Returns whether it went.
    pub fn tick(&mut self, now: Instant, hovered: bool) -> bool {
        if self.front().is_none() {
            return false;
        }
        let stay = self.stay();
        if stay.is_none() || hovered {
            self.since = Some(now);
            return false;
        }
        match (self.since, stay) {
            (Some(at), Some(stay)) if now.duration_since(at) >= stay => {
                self.dismiss(now);
                true
            }
            _ => false,
        }
    }
}

pub enum IslandEvent {
    /// "View": show this session in the main window.
    Open(SharedString),
    /// A row of the list was clicked.
    OpenRow(SharedString),
    /// The session stops what it does; its row asked first.
    Stop(SharedString),
    /// "Later" put the alert about this session away.
    Later(SharedString),
    /// An alert went away, by "Later" or its time.
    Dismissed,
    /// "Approve" or "Deny" on a `Confirm` card.
    Answer {
        key: SharedString,
        req: SharedString,
        approve: bool,
    },
    /// A card's request answered on the card.
    Reply {
        key: SharedString,
        req: SharedString,
        answer: Answer,
    },
    /// A click on the shape, off its buttons and rows.
    Pressed,
    /// A click on the small raccoon: starts or ends a call.
    Face,
    /// An entry of the right-click menu.
    Menu(MenuPick),
}

/// Keeps where the island was dragged to, for this run and the next.
#[cfg(windows)]
fn keep_place(place: Option<crate::settings::IslandPlace>) {
    if let Err(e) = crate::settings::change_now(|s| s.general.island_place = place) {
        eprintln!("arakun: island: could not save its place: {e}");
    }
}

/// Hides the island until `until` (Unix seconds), for this run and the next.
#[cfg(windows)]
fn keep_away(until: Option<u64>) {
    if let Err(e) = crate::settings::change_now(|s| s.general.island_hidden_until = until) {
        eprintln!("arakun: island: could not save until when it hides: {e}");
    }
}

/// The hour "until tomorrow" ends.
const MORNING: i32 = 9;

/// How long the island hides, from its menu.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Away {
    Hour,
    /// Until nine in the morning.
    Tomorrow,
}

impl Away {
    /// When it is back, in Unix seconds.
    fn until(self, now: u64) -> u64 {
        match self {
            Away::Hour => now + 3600,
            Away::Tomorrow => morning(now, crate::platform::local_time, |t| {
                crate::platform::from_local(t.year, t.month, t.day, MORNING, 0)
            }),
        }
    }
}

/// The next nine o'clock that is a night away: asked at two, it is this
/// morning's; asked at seven, tomorrow's.
fn morning(
    now: u64,
    local: impl Fn(u64) -> Option<LocalTime>,
    back: impl Fn(&LocalTime) -> Option<u64>,
) -> u64 {
    const DAY: u64 = 24 * 3600;
    [now, now + DAY]
        .into_iter()
        .filter_map(|day| back(&local(day)?))
        .find(|at| *at >= now + 4 * 3600)
        .unwrap_or(now + DAY)
}

/// `12:42` here.
pub fn clock(at: u64) -> String {
    crate::platform::local_time(at)
        .map(|t| format!("{}:{:02}", t.hour, t.minute))
        .unwrap_or_default()
}

/// What the island's menu shows.
#[derive(Clone, PartialEq, Debug)]
enum Menu {
    Main,
    /// How long to hide.
    Hide,
    /// How long to mute this session, from its row.
    Mute(Row),
}

/// An entry of the right-click menu.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MenuPick {
    /// The app in front, started if it isn't running.
    Open,
    /// The app in front with its Inbox open, which keeps every notice.
    Inbox,
    /// When the island shows from now on.
    Show(Show),
    /// How long to hide the island, which opens on its own rows.
    Hide,
    HideFor(Away),
    /// Of the session the menu is about.
    Mute(MuteFor),
    /// Back to the top center of the main screen.
    Recenter,
    /// Settings, where the island's rows are.
    Settings,
}

impl MenuPick {
    /// The menu of an island set to `show`, top to bottom. `moved`: it isn't
    /// where it starts.
    fn all(show: Show, moved: bool) -> Vec<MenuPick> {
        let mut all = vec![MenuPick::Open, MenuPick::Inbox, MenuPick::Hide];
        if show == Show::Attention {
            all.push(MenuPick::Show(Show::Always));
        }
        if moved {
            all.push(MenuPick::Recenter);
        }
        all.extend([MenuPick::Settings, MenuPick::Show(Show::Off)]);
        all
    }

    /// The rows of `Hide`.
    fn hides(show: Show) -> Vec<MenuPick> {
        let mut all = Vec::new();
        if show != Show::Attention {
            all.push(MenuPick::Show(Show::Attention));
        }
        all.extend([
            MenuPick::HideFor(Away::Hour),
            MenuPick::HideFor(Away::Tomorrow),
        ]);
        all
    }

    /// How long to mute a session, from its row.
    fn mutes(row: &Row) -> Vec<MenuPick> {
        let mut all = vec![MenuPick::Mute(MuteFor::Hour)];
        if row.status.active() {
            all.push(MenuPick::Mute(MuteFor::Finish));
        }
        all.push(MenuPick::Mute(MuteFor::Always));
        if !row.project.is_empty() {
            all.push(MenuPick::Mute(MuteFor::Project));
        }
        all
    }

    /// The small text at the end of its row.
    fn hint(self) -> Option<SharedString> {
        match self {
            // Where it comes back on, once there is no island to ask.
            MenuPick::Show(Show::Off) => Some(crate::t!("island-menu-off-hint")),
            MenuPick::HideFor(away) => {
                let time = clock(away.until(crate::model::unix_now()));
                Some(crate::t!("island-menu-until", time = time))
            }
            _ => None,
        }
    }

    /// `project`: the one of the session the menu is about.
    fn label(self, project: &str) -> SharedString {
        match self {
            MenuPick::Mute(MuteFor::Hour) => crate::t!("island-menu-hour"),
            MenuPick::Mute(MuteFor::Finish) => crate::t!("island-mute-finish"),
            MenuPick::Mute(MuteFor::Always) => crate::t!("island-mute-always"),
            MenuPick::Mute(MuteFor::Project) => {
                crate::t!("island-mute-project", project = project)
            }
            MenuPick::Hide => crate::t!("island-menu-hide-title"),
            MenuPick::HideFor(Away::Hour) => crate::t!("island-menu-hour"),
            MenuPick::HideFor(Away::Tomorrow) => crate::t!("island-menu-tomorrow"),
            MenuPick::Open => crate::t!("island-menu-open"),
            MenuPick::Inbox => crate::t!("island-menu-inbox"),
            MenuPick::Show(Show::Attention) => crate::t!("island-menu-hide"),
            MenuPick::Show(Show::Always) => crate::t!("island-menu-always"),
            MenuPick::Recenter => crate::t!("island-menu-recenter"),
            MenuPick::Settings => crate::t!("island-menu-settings"),
            MenuPick::Show(Show::Off) => crate::t!("island-menu-off"),
        }
    }

    fn icon(self) -> &'static str {
        match self {
            MenuPick::Open => "icons/app-window.svg",
            MenuPick::Inbox => "icons/inbox.svg",
            MenuPick::Hide => "icons/view-off.svg",
            MenuPick::Show(Show::Attention) => "icons/notification01.svg",
            MenuPick::HideFor(_) | MenuPick::Mute(MuteFor::Hour | MuteFor::Finish) => {
                "icons/clock01.svg"
            }
            MenuPick::Mute(_) => "icons/notification-off01.svg",
            MenuPick::Show(Show::Always) => "icons/view.svg",
            MenuPick::Recenter => "icons/arrow-up02.svg",
            MenuPick::Settings => "icons/settings01.svg",
            MenuPick::Show(Show::Off) => "icons/cancel01.svg",
        }
    }
}

/// How loud the microphone and the voice are right now, 0 to 1: a call
/// writes them from its audio threads, the waveform reads them each frame.
#[derive(Default)]
pub struct Levels {
    mic: AtomicU32,
    out: AtomicU32,
}

impl Levels {
    #[cfg(feature = "coderlabs")]
    pub fn set_mic(&self, v: f32) {
        self.mic.store(v.to_bits(), Ordering::Relaxed);
    }

    #[cfg(feature = "coderlabs")]
    pub fn set_out(&self, v: f32) {
        self.out.store(v.to_bits(), Ordering::Relaxed);
    }

    fn get(&self, listening: bool) -> f32 {
        f32::from_bits(if listening { &self.mic } else { &self.out }.load(Ordering::Relaxed))
    }
}

/// A call on the island: listening or speaking, what each side last said.
struct CallView {
    phase: Phase,
    user: SharedString,
    assistant: SharedString,
    levels: Arc<Levels>,
    /// The level the bars show, eased toward the live one.
    shown: f32,
}

/// A critically-underdamped spring (stiffness 380, damping 26): a hint of
/// overshoot, settled in about 0.4 s.
#[derive(Clone, Copy)]
struct Spring {
    x: f32,
    v: f32,
}

impl Spring {
    fn step(&mut self, target: f32, dt: f32) {
        const K: f32 = 380.;
        const C: f32 = 26.;
        let n = (dt / (1. / 240.)).ceil().max(1.);
        let h = dt / n;
        for _ in 0..n as usize {
            self.v += (K * (target - self.x) - C * self.v) * h;
            self.x += self.v * h;
        }
    }

    fn settled(&self, target: f32) -> bool {
        (self.x - target).abs() < 0.05 && self.v.abs() < 0.5
    }
}

/// Whether the pointer is really on a card. A card can drop under a pointer
/// that rests on the window below (its tabs), and that must not hold the card
/// or catch the next click: it only counts once the pointer moves on the card
/// after the card settled. Any change of card or island starts it over, since
/// gpui sends no leave for a card that is gone.
#[derive(Default)]
struct CardHover {
    /// The card (by its seq) the pointer is on.
    hot: Option<u64>,
    /// Where the pointer was on that card when it settled.
    anchor: Option<(u64, Point<Pixels>)>,
}

impl CardHover {
    /// The pointer moved to `at` on card `seq`; returns whether that made it hot.
    fn moved(&mut self, seq: u64, at: Point<Pixels>, settled: bool) -> bool {
        if self.hot == Some(seq) {
            return false;
        }
        match self.anchor {
            // Moves before the card settled don't count: the anchor follows them.
            Some((s, from)) if s == seq && settled => {
                if (at.x - from.x).abs() + (at.y - from.y).abs() > px(4.) {
                    self.hot = Some(seq);
                    return true;
                }
            }
            _ => self.anchor = Some((seq, at)),
        }
        false
    }

    fn is_hot(&self, seq: u64) -> bool {
        self.hot == Some(seq)
    }

    /// Starts over; returns whether a card was hot.
    fn reset(&mut self) -> bool {
        self.anchor = None;
        self.hot.take().is_some()
    }
}

/// An alert's card: a shape of its own that drips out of the island, hangs
/// under it and melts back in when the alert goes.
struct Card {
    seq: u64,
    alert: Alert,
    /// The sessions it lists, when several finished.
    together: Vec<Finished>,
    /// The height it had before it was about more or fewer sessions, and since when.
    grew: Option<(f32, Instant)>,
    born: Instant,
    /// When it started to melt back in.
    gone: Option<Instant>,
    /// Measured on the first frame it is drawn.
    layout: Option<CardLayout>,
}

impl Card {
    /// How high it is now, on its way to `h`.
    fn height(&self, h: f32, still: bool) -> f32 {
        match self.grew {
            Some((from, at)) if !still => lerp(
                from,
                h,
                smoothstep(0., GROW_FOR, at.elapsed().as_secs_f32()),
            ),
            _ => h,
        }
    }
}

/// A session on the card of several that finished.
#[derive(Clone, PartialEq, Debug)]
struct Finished {
    key: SharedString,
    name: SharedString,
    /// The start of its last reply.
    says: SharedString,
    at: Instant,
}

/// The card of several sessions that finished: what it says, and its rows.
/// `rows` is where their names and projects are.
fn gathered(all: &[(&Alert, Instant)], rows: &[Row]) -> Option<(Alert, Vec<Finished>)> {
    let first = all.first()?.0;
    let row = |key: &SharedString| rows.iter().find(|r| r.key == *key);
    let mut places: Vec<SharedString> = Vec::new();
    for project in all.iter().filter_map(|(a, _)| Some(&row(&a.key)?.project)) {
        if !project.is_empty() && !places.contains(project) {
            places.push(project.clone());
        }
    }
    let list = all
        .iter()
        .map(|(a, at)| Finished {
            key: a.key.clone(),
            name: match row(&a.key) {
                Some(r) if !r.name.is_empty() => r.name.clone(),
                Some(r) => r.model.clone(),
                None => a.title.clone(),
            },
            says: a.subtitle.clone(),
            at: *at,
        })
        .collect();
    let alert = Alert {
        title: crate::t!("island-finished-title", count = all.len()),
        subtitle: match &places[..] {
            [] => SharedString::default(),
            [only] => crate::t!("island-finished-in", project = only.as_ref()),
            [a, b] => crate::t!("island-finished-in-two", one = a.as_ref(), two = b.as_ref()),
            more => crate::t!("island-finished-in-many", count = more.len()),
        },
        ..first.clone()
    };
    Some((alert, list))
}

/// The card's text as measured, and the size around it.
#[derive(Clone)]
struct CardLayout {
    title: SharedString,
    body: SharedString,
    body_lines: usize,
    /// The height of what the card asks about: the command, or the choices.
    ask_h: f32,
    /// Whether all of it shows. Nobody can allow what they can't read whole.
    whole: bool,
    pill: bool,
    w: f32,
    h: f32,
}

impl CardLayout {
    /// Where the text column starts: past the raccoon, or past the badge or picture.
    fn text_x(alert: &Alert) -> f32 {
        if alert.kind.session() {
            18. + BIG_W + 12.
        } else {
            14. + Self::face(alert) + 12.
        }
    }

    /// The badge's or picture's side, on a notice.
    fn face(alert: &Alert) -> f32 {
        if alert.image.is_empty() && alert.brand.is_empty() {
            BADGE
        } else {
            AVATAR
        }
    }

    /// `listed`: how many sessions it lists under its text.
    fn measure(alert: &Alert, listed: usize, window: &Window, cx: &App) -> CardLayout {
        let flat = |s: &str| SharedString::from(s.split_whitespace().collect::<Vec<_>>().join(" "));
        let (title, body) = (flat(&alert.title), flat(&alert.subtitle));
        let session = alert.kind.session();
        // Only a card that takes an answer keeps its buttons on it; the others
        // show theirs over it on hover, so they take no room.
        let buttons = alert.answerable();
        let bold = gpui::Font {
            weight: FontWeight::SEMIBOLD,
            ..theme::sans()
        };
        let plain = theme::sans();
        let tx = Self::text_x(alert);
        if !buttons && !session {
            let room = PILL_W - tx - 18.;
            let wide = |text: &SharedString, font: &gpui::Font, size: f32| {
                let run = TextRun {
                    len: text.len(),
                    font: font.clone(),
                    color: gpui::white(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                window
                    .text_system()
                    .shape_line(text.clone(), px(size), &[run], None)
                    .width
            };
            if wide(&title, &bold, TITLE_SIZE) <= px(room)
                && wide(&body, &plain, BODY_SIZE) <= px(room)
            {
                return CardLayout {
                    title,
                    body,
                    body_lines: 1,
                    ask_h: 0.,
                    whole: true,
                    pill: true,
                    w: PILL_W,
                    h: PILL_H,
                };
            }
        }
        let room = CARD_W - tx - 18.;
        let title_lines = lines(&title, bold, TITLE_SIZE, room, TITLE_LINES, window, cx);
        let most = body_most(alert);
        let body_lines = lines(&body, plain, BODY_SIZE, room, most + 1, window, cx);
        let read = body_lines <= most;
        let body_lines = body_lines.min(most);
        let text_h = title_lines as f32 * TITLE_LH
            + if body_lines > 0 {
                3. + body_lines as f32 * BODY_LH
            } else {
                0.
            };
        let face = if session {
            BIG_W * 166. / 212.
        } else {
            Self::face(alert)
        };
        let foot = if buttons { 12. + BUTTON_H + 14. } else { 14. };
        let (ask_h, whole) = match &alert.ask {
            Some(Ask::Permission(what)) => {
                let mono = gpui::font(theme::FONT_MONO);
                let room = CARD_W - 36. - 2. * CODE_PAD;
                let n = lines(what, mono, CODE_SIZE, room, CODE_LINES + 1, window, cx);
                (
                    n.min(CODE_LINES) as f32 * BODY_LH + 2. * CODE_PAD,
                    n <= CODE_LINES,
                )
            }
            Some(Ask::Choices(_)) if !read => (0., false),
            Some(Ask::Choices(all)) => (
                all.len() as f32 * (CHOICE_H + CHOICE_GAP) - CHOICE_GAP,
                true,
            ),
            None => (listed.min(MAX_ROWS) as f32 * ROW_H, true),
        };
        let gap = if ask_h > 0. { ASK_GAP } else { 0. };
        CardLayout {
            title,
            body,
            body_lines,
            ask_h,
            whole,
            pill: false,
            w: CARD_W,
            h: 14. + face.max(text_h) + gap + ask_h + foot,
        }
    }
}

/// How many lines `text` takes wrapped to `width`, at most `max`: the same
/// truncation and wrapping a div with `line_clamp(max).text_ellipsis()` does.
fn lines(
    text: &SharedString,
    font: gpui::Font,
    size: f32,
    width: f32,
    max: usize,
    window: &Window,
    cx: &App,
) -> usize {
    if text.is_empty() {
        return 0;
    }
    let runs = [TextRun {
        len: text.len(),
        font: font.clone(),
        color: gpui::white(),
        background_color: None,
        underline: None,
        strikethrough: None,
    }];
    let mut wrapper = cx.text_system().line_wrapper(font, px(size));
    let (text, runs) =
        wrapper.truncate_wrapped_line(text.clone(), px(width), max, "…", &runs, TruncateFrom::End);
    match window
        .text_system()
        .shape_text(text, px(size), &runs, Some(px(width)), Some(max))
    {
        Ok(shaped) => shaped
            .iter()
            .map(|l| l.wrap_boundaries().len() + 1)
            .sum::<usize>()
            .min(max),
        Err(_) => max,
    }
}

/// Where the card is at a moment, in the window's pixels.
#[derive(Clone, Copy, Debug)]
struct CardGeom {
    w: f32,
    h: f32,
    top: f32,
    /// How strongly it joins the island, 0 to 1: the fillets of the neck.
    join: f32,
    /// How far the facing edges bow toward each other after the neck snaps.
    bulge: f32,
    /// The content's opacity.
    alpha: f32,
}

/// A spring from 0 to 1 let go at `t` = 0 (mass 1, stiffness `k`, damping `c`).
fn spring(t: f32, k: f32, c: f32) -> f32 {
    if t <= 0. {
        return 0.;
    }
    let w0 = k.sqrt();
    let z = c / (2. * w0);
    let wd = w0 * (1. - z * z).sqrt();
    1. - (-z * w0 * t).exp() * ((wd * t).cos() + z * w0 / wd * (wd * t).sin())
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// The card `t` s into dripping out of an island `iw` by `ih`: its width,
/// height and top. It starts small and hidden inside, then drops and grows.
fn drip(w: f32, h: f32, iw: f32, ih: f32, t: f32) -> (f32, f32, f32) {
    let (fall, grow) = (spring(t, 130., 12.), spring(t - 0.07, 190., 19.));
    let (w0, h0) = (iw.min(w) * 0.55, 6.);
    (
        lerp(w0, w, grow),
        lerp(h0, h, grow),
        lerp(ih - h0 - 4., ih + CARD_GAP, fall),
    )
}

/// When the neck snaps: the gap first reaches most of `CARD_GAP` (whatever the sizes).
fn snap_at() -> f32 {
    static AT: LazyLock<f32> = LazyLock::new(|| {
        (0..1500)
            .map(|ms| ms as f32 / 1000.)
            .find(|&t| drip(1., 1., 1., 0., t).2 >= 0.7 * CARD_GAP)
            .unwrap_or(0.2)
    });
    *AT
}

/// The card `t` s after it started to drip out and, once going, `melt` s after
/// it started back in. The neck between it and the island grows in, snaps
/// with a wobble as the card drops, forms again as it rises and lets go
/// before it is fully in.
fn card_geom(w: f32, h: f32, iw: f32, ih: f32, t: f32, melt: Option<f32>) -> CardGeom {
    let (mut cw, mut ch, mut top) = drip(w, h, iw, ih, t);
    let s = t - snap_at();
    let mut join = if s < 0. {
        smoothstep(0., 0.12, t)
    } else {
        1. - smoothstep(0., 0.09, s)
    };
    let mut bulge = if s < 0. {
        0.
    } else {
        3.2 * (-s / 0.11).exp() * (TAU * 6.5 * s).cos()
    };
    let mut alpha = smoothstep(0.02, 0.2, s);
    if let Some(m) = melt {
        let (rise, shrink) = (spring(m, 260., 20.), spring(m - 0.08, 300., 24.));
        cw = lerp(cw, iw * 0.6, shrink);
        ch = lerp(ch, 4., shrink);
        top = lerp(top, ih - 14., rise);
        // Joined again as the gap closes, and let go while the card finishes
        // going in: nothing may hang under the island when it is removed.
        join = join.max(smoothstep(14., 3., top - ih)) * (1. - smoothstep(0.6, 0.95, shrink));
        bulge = 0.;
        alpha *= 1. - smoothstep(0., 0.12, m);
    }
    CardGeom {
        w: cw,
        h: ch,
        top,
        join,
        bulge,
        alpha,
    }
}

/// The island's little bounce `melt` s after a card started back in.
fn bounce(melt: f32) -> f32 {
    let s = melt - 0.24;
    if s <= 0. {
        0.
    } else {
        2.6 * (-s / 0.13).exp() * (TAU * 5. * s).sin()
    }
}

/// The card's corner radius: a pill's for a short card, 26 for a tall one.
fn card_radius(full_h: f32, w: f32, h: f32) -> f32 {
    (if full_h > 60. { 26. } else { full_h / 2. })
        .min(h / 2.)
        .min(w / 2.)
}

/// A rounded rectangle centered on the window's middle (x = 0 here).
#[derive(Clone, Copy, Debug)]
struct Rounded {
    hw: f32,
    top: f32,
    bottom: f32,
    r: f32,
}

impl Rounded {
    /// Signed distance from (x, y), negative inside.
    fn sd(&self, x: f32, y: f32) -> f32 {
        let hh = (self.bottom - self.top) / 2.;
        let qx = x.abs() - self.hw + self.r;
        let qy = (y - self.top - hh).abs() - hh + self.r;
        qx.max(0.).hypot(qy.max(0.)) + qx.max(qy).min(0.) - self.r
    }

    /// The outline's nearest point to (x, y), which is outside.
    fn nearest(&self, x: f32, y: f32) -> (f32, f32) {
        let ix = x.clamp(-(self.hw - self.r), self.hw - self.r);
        let iy = y.clamp(
            self.top + self.r,
            (self.bottom - self.r).max(self.top + self.r),
        );
        let (dx, dy) = (x - ix, y - iy);
        let d = dx.hypot(dy).max(1e-4);
        (ix + dx / d * self.r, iy + dy / d * self.r)
    }

    /// Narrowed toward its middle, `s` of its straight edges left.
    fn narrowed(self, s: f32) -> Rounded {
        Rounded {
            hw: self.r + (self.hw - self.r) * s,
            ..self
        }
    }
}

/// The right side of the neck: a ball of radius `r` wedged between the island
/// and the card, as near the middle as it gets. Its arc between the two
/// points it touches is the concave fillet. `None` when the ball passes
/// between them: nothing joins them.
fn wedge(island: Rounded, card: Rounded, r: f32) -> Option<[(f32, f32); 3]> {
    if r < 0.5 {
        return None;
    }
    // The ball's center stays r off the island: along its bottom, round its
    // corner and up its side, until it is r off the card too.
    let flat = island.hw - island.r;
    let round = island.r + r;
    let quarter = round * FRAC_PI_2;
    let end = flat + quarter + (island.bottom - island.r - SHOULDER).max(0.);
    let at = |s: f32| {
        if s <= flat {
            (s, island.bottom + r)
        } else if s <= flat + quarter {
            let a = (s - flat) / round;
            (
                flat + round * a.sin(),
                island.bottom - island.r + round * a.cos(),
            )
        } else {
            (
                island.hw + r,
                island.bottom - island.r - (s - flat - quarter),
            )
        }
    };
    let off = |s: f32| {
        let (x, y) = at(s);
        card.sd(x, y) - r
    };
    if off(0.) >= 0. {
        return None;
    }
    let (mut lo, mut hi) = (0., 0.);
    while off(hi) < 0. {
        if hi >= end {
            return None;
        }
        lo = hi;
        hi = (hi + 1.).min(end);
    }
    for _ in 0..12 {
        let mid = (lo + hi) / 2.;
        if off(mid) < 0. { lo = mid } else { hi = mid }
    }
    let c = at(hi);
    Some([c, island.nearest(c.0, c.1), card.nearest(c.0, c.1)])
}

pub struct Island {
    start: Instant,
    last: Option<Instant>,
    /// Motion is reduced: working dots hold still. Read at each render.
    still: bool,
    /// The pointer is on the list's last row, whose highlight is painted.
    /// The row of the list or the menu under the pointer.
    row_hover: Option<usize>,
    /// When the last frames were painted, for `arakun island fps`.
    frames: std::collections::VecDeque<Instant>,
    phase: Phase,
    /// A phase held by `arakun island` or the demo instead of the agents' own.
    held: Option<Phase>,
    feed: Feed,
    alerts: Alerts,
    /// What the island shows while a card hangs under it: the agents' phase or the call's.
    base: Phase,
    card: Option<Card>,
    /// When the last card started back in, for the island's bounce.
    melted: Option<Instant>,
    /// The confirmation card on screen, since when, and whether the pointer has
    /// been off the island since: "Approve" counts only for a pointer that came to it.
    armed: Option<(u64, Instant, bool)>,
    /// When an agent was last busy.
    busy_at: Option<Instant>,
    hovered: bool,
    /// Whether the pointer is really on the card: its buttons show only then,
    /// the way a phone shows a notification's actions on a swipe.
    card_hover: CardHover,
    /// Bumped on every pointer change, so a delayed leave knows if it still holds.
    leaving: u64,
    /// Off after a click, so the next state shows under the pointer.
    peek: bool,
    /// The right-click menu is open. A card waits until it closes.
    menu: Option<Menu>,
    /// Hidden from the menu until then, in Unix seconds: no card comes out.
    away_until: u64,
    /// What it shows no cards for, as the settings last said.
    muted: Vec<Muted>,
    /// The session whose row asks whether to stop it, and since when.
    stopping: Option<(SharedString, Instant)>,
    /// When a menu opened from a click in the island, until the pointer has
    /// been on it: the click may have been lower than all of the menu.
    #[cfg(windows)]
    menu_waits: Option<Instant>,
    /// A window is maximized here and the island shrinks for it (Windows).
    shrunk: bool,
    /// The pointer rested on the line, so the island is back until it leaves.
    rested: bool,
    /// An app is full screen here (Windows): the island and its cards wait.
    covered: bool,
    pinned: bool,
    view: View,
    prev: Option<(View, Instant)>,
    from: f32,
    progress: f32,
    w: Spring,
    h: Spring,
    region: Option<Vec<[i32; 4]>>,
    /// The top edge of the screen the island is on.
    edge: Edge,
    /// Whether the pointer is on the island, as `track_pointer` last saw it,
    /// and when it last looked at the screens.
    #[cfg(target_os = "macos")]
    pointer_on: bool,
    #[cfg(target_os = "macos")]
    last_pointer: Option<(f32, f32)>,
    #[cfg(target_os = "macos")]
    pointer_still_since: Instant,
    #[cfg(target_os = "macos")]
    screens_at: Instant,
    /// The island's window, once it has drawn.
    #[cfg(windows)]
    window: Option<win::Handle>,
    /// The island follows the pointer.
    #[cfg(windows)]
    dragged: bool,
    /// On the bottom edge of the screen (Windows): everything opens upwards.
    up: bool,
    tick_wake: futures::channel::mpsc::UnboundedSender<()>,
    tick_asleep: std::rc::Rc<std::cell::Cell<bool>>,
    call: Option<CallView>,
    /// A meeting being recorded: its levels and the one the green wave shows.
    recording: Option<(Arc<Levels>, f32)>,
    /// When the island is out, as the app last said.
    show: Show,
    presence: Presence,
    /// Out, or tucked into the top edge (`Show::Attention`).
    out: bool,
    /// "Show the island" brought it out until then.
    revealed_until: Option<Instant>,
    small: Entity<Mascot>,
    big: Entity<Mascot>,
}

impl EventEmitter<IslandEvent> for Island {}

impl Island {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let (tick_wake, mut tick_rx) = futures::channel::mpsc::unbounded();
        let tick_asleep = std::rc::Rc::new(std::cell::Cell::new(false));
        let asleep = tick_asleep.clone();
        // Times alerts out and lets the raccoon doze off; sleeps with no timer when idle.
        cx.spawn(async move |this, cx| {
            loop {
                let wait = match this.update(cx, |island, _| island.next_tick_wait()) {
                    Ok(wait) => wait,
                    Err(_) => break,
                };
                asleep.set(true);
                match wait {
                    Some(d) => {
                        let timer = std::pin::pin!(cx.background_executor().timer(d));
                        futures::future::select(timer, tick_rx.next()).await;
                    }
                    None => {
                        if tick_rx.next().await.is_none() {
                            break;
                        }
                    }
                }
                asleep.set(false);
                // Drain any queued wake signals before computing the next deadline.
                while tick_rx.try_recv().is_ok() {}
                let alive = this.update(cx, |island, cx| {
                    // A card waits while it is really hovered; one that just
                    // sits under a resting pointer times out as usual.
                    // Under a full screen app nobody has seen it yet.
                    let hold = island.covered
                        || island.away()
                        || island.hovered && (island.card.is_none() || island.card_is_hot());
                    if island.alerts.tick(Instant::now(), hold) {
                        cx.emit(IslandEvent::Dismissed);
                    }
                    island.refresh(cx);
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
        // macOS says nothing while a window ignores the pointer: ask where it is.
        #[cfg(target_os = "macos")]
        cx.spawn(async move |this, cx| {
            while let Ok(wait) = this.update(cx, |island, cx| island.track_pointer(cx)) {
                cx.background_executor().timer(wait).await;
            }
        })
        .detach();
        #[cfg(windows)]
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(LOOK_EVERY).await;
                let alive = this.update(cx, |island, cx| {
                    if !island.dragged {
                        // "Show now" in Settings, or saved by another run.
                        let until = crate::settings::island_hidden_until().unwrap_or(0);
                        if until != island.away_until {
                            island.set_away(until, cx);
                        }
                        let muted = crate::settings::read(|s| s.general.island_muted.clone());
                        if muted != island.muted {
                            island.muted = muted;
                            island.refresh(cx);
                            cx.notify();
                        }
                        island.follow_size(cx);
                        island.go_home(cx);
                        island.look_for_full_screen(cx);
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
        let edge = screen_edge();
        let show = starting_show(std::env::var(SHOW_VAR).ok().as_deref());
        let view = View::Compact(Phase::Sleeping);
        let (w, h) = view.size(edge);
        let mut island = Island {
            still: false,
            row_hover: None,
            start: Instant::now(),
            frames: Default::default(),
            last: None,
            phase: Phase::Sleeping,
            held: None,
            feed: Feed::default(),
            alerts: Alerts {
                gather: cfg!(windows),
                ..Alerts::default()
            },
            base: Phase::Sleeping,
            card: None,
            melted: None,
            armed: None,
            busy_at: None,
            hovered: false,
            card_hover: CardHover::default(),
            leaving: 0,
            peek: true,
            menu: None,
            away_until: 0,
            muted: Vec::new(),
            stopping: None,
            #[cfg(windows)]
            menu_waits: None,
            covered: false,
            shrunk: false,
            rested: false,
            pinned: false,
            view,
            prev: None,
            from: w * 0.4,
            progress: 0.,
            w: Spring { x: w * 0.6, v: 0. },
            h: Spring { x: h, v: 0. },
            region: None,
            edge,
            #[cfg(target_os = "macos")]
            pointer_on: false,
            #[cfg(target_os = "macos")]
            last_pointer: None,
            #[cfg(target_os = "macos")]
            pointer_still_since: Instant::now(),
            #[cfg(target_os = "macos")]
            screens_at: Instant::now(),
            #[cfg(windows)]
            window: None,
            #[cfg(windows)]
            dragged: false,
            up: false,
            tick_wake,
            tick_asleep,
            call: None,
            recording: None,
            show,
            presence: Presence::default(),
            out: show == Show::Always,
            revealed_until: None,
            small: cx.new(|cx| raccoon(SMALL_W, cx)),
            big: cx.new(|cx| raccoon(BIG_W, cx)),
        };
        island.go(Phase::Sleeping, Phase::Sleeping, cx);
        island
    }

    pub fn phase(&self) -> Phase {
        self.phase
    }

    /// The pointer, which a window that ignores it hears nothing of: lets the
    /// clicks through unless it is on the island, and tells the island when it
    /// comes and goes. Returns whether it is near, to look again soon. Now and
    /// then it also follows the screen (a lid closed, a monitor plugged in).
    #[cfg(target_os = "macos")]
    fn track_pointer(&mut self, cx: &mut Context<Self>) -> Duration {
        if self.screens_at.elapsed() >= SCREENS_EVERY {
            self.screens_at = Instant::now();
            if let Some(edge) = mac::follow_screen()
                && edge != self.edge
            {
                self.edge = edge;
                cx.notify();
            }
        }
        let Some((x, y)) = mac::pointer() else {
            return POINTER_IDLE;
        };
        let moved = self
            .last_pointer
            .is_none_or(|(px, py)| (px - x).abs() > 0.5 || (py - y).abs() > 0.5);
        if moved {
            self.last_pointer = Some((x, y));
            self.pointer_still_since = Instant::now();
        }
        let on = !passthrough()
            && self.region.iter().flatten().any(|r| {
                let (x, y) = (x - r[0] as f32, y - r[1] as f32);
                x >= 0. && y >= 0. && x < r[2] as f32 && y < r[3] as f32
            });
        if on != self.pointer_on {
            self.pointer_on = on;
            mac::click_through(!on);
            self.hover(on, cx);
        }
        // Near is a margin around the island itself, so the fast poll runs
        // only while the pointer is about to reach it.
        let near = self.region.iter().flatten().any(|r| {
            let (x, y) = (x - r[0] as f32, y - r[1] as f32);
            x >= -POINTER_MARGIN
                && y >= -POINTER_MARGIN
                && x < r[2] as f32 + POINTER_MARGIN
                && y < r[3] as f32 + POINTER_MARGIN
        });
        if near {
            POINTER_NEAR
        } else {
            let still = self.pointer_still_since.elapsed();
            if still >= POINTER_IDLE_AFTER {
                POINTER_IDLE
            } else if still >= POINTER_STILL_AFTER {
                POINTER_STILL
            } else {
                POINTER_FAR
            }
        }
    }

    /// How long until an alert expires or the island falls asleep; `None` when
    /// already asleep with no timed alerts so the background loop parks at zero wakeups.
    fn next_tick_wait(&self) -> Option<Duration> {
        let now = Instant::now();
        let hold = self.covered
            || self.away()
            || self.hovered && (self.card.is_none() || self.card_is_hot());
        let alert_wait = self.alerts.next_deadline(now, hold);
        let sleep_wait = if self.feed.rows.iter().any(|r| r.status.active()) {
            None
        } else {
            self.busy_at.and_then(|t| {
                let elapsed = t.elapsed();
                (elapsed < SLEEP_AFTER).then(|| {
                    SLEEP_AFTER
                        .saturating_sub(elapsed)
                        .max(Duration::from_millis(50))
                })
            })
        };
        let reveal_wait = self
            .revealed_until
            .map(|t| t.saturating_duration_since(now))
            .filter(|d| !d.is_zero());
        [alert_wait, sleep_wait, reveal_wait, self.presence.wait(now)]
            .into_iter()
            .flatten()
            .min()
    }

    /// New data from the shell; redraws only when something shown changed.
    pub fn set_feed(&mut self, feed: Feed, cx: &mut Context<Self>) {
        let now = Instant::now();
        if feed.rows.iter().any(|r| r.status.active()) {
            self.busy_at = Some(now);
        }
        // Gone stale: the user is on it, or the question was answered.
        let rows = &feed.rows;
        self.alerts.retain(now, |a| {
            a.kind == AlertKind::Confirm
                || feed.viewing.as_ref() != Some(&a.key)
                    && (a.kind != AlertKind::Input
                        || rows
                            .iter()
                            .any(|r| r.key == a.key && r.status == Status::Waiting))
        });
        if let Some(show) = feed.show {
            self.show = show;
        }
        if feed != self.feed {
            self.feed = feed;
            cx.notify();
        }
        self.refresh(cx);
    }

    /// "Show the island": out for `REVEAL_FOR` though nothing needs the user.
    pub fn reveal(&mut self, cx: &mut Context<Self>) {
        #[cfg(windows)]
        if self.away() {
            keep_away(None);
            self.away_until = 0;
        }
        self.revealed_until = Some(Instant::now() + REVEAL_FOR);
        self.refresh(cx);
    }

    /// Something the user should see, or something they asked for: what
    /// brings a hiding island out.
    fn calling(&self, now: Instant) -> bool {
        // A recording doesn't refresh the island when it starts, so it
        // isn't promised here though it counts once something else does.
        self.alerts.front().is_some()
            || self
                .feed
                .rows
                .iter()
                .any(|r| needs_you(std::slice::from_ref(r)) && !self.is_muted(r))
            || self.call.is_some()
            || self.recording.is_some()
            || self.held.is_some()
            || self.pinned
            || self.menu.is_some()
            || self.hovered
            || self.revealed_until.is_some_and(|t| t > now)
    }

    /// Hidden from its menu for a while.
    fn away(&self) -> bool {
        self.away_until != 0 && self.away_until > crate::model::unix_now()
    }

    /// Hides it until `until`, or brings it back with 0. What waited to be
    /// told is in the Inbox; a request still open shows once the island is back.
    #[cfg(windows)]
    fn set_away(&mut self, until: u64, cx: &mut Context<Self>) {
        self.away_until = until;
        if self.away() {
            self.revealed_until = None;
            self.alerts.retain(Instant::now(), waits_for_answer);
        }
        self.refresh(cx);
        cx.notify();
    }

    pub fn alert(&mut self, alert: Alert, cx: &mut Context<Self>) {
        if self.away() && !waits_for_answer(&alert) {
            return;
        }
        if !self.muted.is_empty() {
            let project = project_of(&self.feed.rows, &alert.key);
            let now = crate::model::unix_now();
            if mute::silences(&self.muted, &alert.key, project, alert.kind, now) {
                return;
            }
            let mut left = self.muted.clone();
            if mute::finish(&mut left, &alert.key, alert.kind) {
                self.change_muted(|all, _| *all = left.clone(), cx);
            }
        }
        let held = self.card_is_hot();
        self.alerts.push(alert, Instant::now(), held);
        self.busy_at = Some(Instant::now());
        self.refresh(cx);
    }

    /// Drops the alerts no longer true: an answered request, a gone app's sessions.
    pub fn retain_alerts(&mut self, keep: impl Fn(&Alert) -> bool, cx: &mut Context<Self>) {
        self.alerts.retain(Instant::now(), keep);
        self.refresh(cx);
    }

    /// Nothing ran here: the raccoon may sleep right away.
    pub fn forget_busy(&mut self, cx: &mut Context<Self>) {
        self.busy_at = None;
        self.refresh(cx);
    }

    /// Shows `phase` whatever the agents do, until `None`; a held alert needs one queued.
    pub fn hold(&mut self, phase: Option<Phase>, cx: &mut Context<Self>) {
        self.held = phase;
        self.peek = false;
        self.refresh(cx);
    }

    pub fn pin(&mut self, on: bool, cx: &mut Context<Self>) {
        self.pinned = on;
        self.refresh(cx);
        cx.notify();
    }

    pub fn pinned(&self) -> bool {
        self.pinned
    }

    /// A call starts (with the levels its waveform follows) or ends.
    #[cfg(feature = "coderlabs")]
    pub fn set_call(&mut self, levels: Option<Arc<Levels>>, cx: &mut Context<Self>) {
        self.call = levels.map(|levels| CallView {
            phase: Phase::Listening,
            user: SharedString::default(),
            assistant: SharedString::default(),
            levels,
            shown: 0.,
        });
        self.peek = false;
        self.refresh(cx);
        cx.notify();
    }

    /// Recording a meeting: the closed island shows a green wave instead of its dot.
    #[cfg(feature = "coderlabs")]
    pub fn set_recording(&mut self, levels: Option<Arc<Levels>>, cx: &mut Context<Self>) {
        self.recording = levels.map(|l| (l, 0.));
        cx.notify();
    }

    #[cfg(feature = "coderlabs")]
    pub fn call_phase(&mut self, phase: Phase, cx: &mut Context<Self>) {
        if let Some(c) = &mut self.call
            && c.phase != phase
        {
            c.phase = phase;
            self.refresh(cx);
        }
    }

    #[cfg(feature = "coderlabs")]
    pub fn captions(&mut self, user: &str, assistant: &str, cx: &mut Context<Self>) {
        if let Some(c) = &mut self.call {
            c.user = user.to_string().into();
            c.assistant = assistant.to_string().into();
            cx.notify();
        }
    }

    /// Follows the agents, the held phase and the alert queue.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        let alert = self.alerts.front().is_some();
        let quiet = self.busy_at.map(|t| t.elapsed());
        let rows = &self.feed.rows;
        let phase = match self.held {
            Some(Phase::Alert) if !alert => phase_for(rows, false, quiet),
            Some(p) => p,
            // In a call the voice reads the cards out; hovering shows the one waiting.
            None => match &self.call {
                Some(c) if !alert || !self.hovered => c.phase,
                _ => phase_for(rows, alert, quiet),
            },
        };
        // Under a card the island keeps showing the agents, or the call.
        let base = match &self.call {
            _ if phase != Phase::Alert => phase,
            Some(c) => c.phase,
            None => phase_for(rows, false, quiet),
        };
        if (phase, base) != (self.phase, self.base) {
            self.go(phase, base, cx);
        } else {
            // Waiting turned working and so on; a mood it already has is a no-op.
            let mood = self.small_mood();
            self.small.update(cx, |m, _| m.set_mood(mood));
        }
        let now = Instant::now();
        let out =
            self.presence.out(self.show, self.calling(now), now) && !self.covered && !self.away();
        if out != self.out {
            self.out = out;
            cx.notify();
        }
        self.sync_card(cx);
        if self.next_tick_wait().is_some() && self.tick_asleep.replace(false) {
            let _ = self.tick_wake.unbounded_send(());
        }
    }

    /// Starts the front alert's card dripping out, or melts the one out back
    /// in once its alert went. The next drips only after the last is back in.
    fn sync_card(&mut self, cx: &mut Context<Self>) {
        let now = Instant::now();
        let want = self
            .alerts
            .front()
            .filter(|_| {
                self.phase == Phase::Alert
                    && !self.pinned
                    && self.menu.is_none()
                    && !self.covered
                    && !self.away()
            })
            .map(|(seq, a)| {
                let (alert, together) = gathered(&self.alerts.together(), &self.feed.rows)
                    .unwrap_or_else(|| (a.clone(), Vec::new()));
                (seq, alert, together)
            });
        match &mut self.card {
            Some(card) if card.gone.is_some() => {}
            Some(card) => match want {
                // One more session finished, or one was seen.
                Some((seq, alert, together)) if seq == card.seq => {
                    if card.alert != alert || card.together != together {
                        if let Some(l) = card.layout.take() {
                            card.grew = Some((card.height(l.h, false), now));
                        }
                        card.alert = alert;
                        card.together = together;
                        cx.notify();
                    }
                }
                _ => {
                    card.gone = Some(now);
                    self.melted = Some(now);
                    self.card_hover.reset();
                    cx.notify();
                }
            },
            None => {
                if let Some((seq, alert, together)) = want {
                    let mood = match alert.kind {
                        AlertKind::Input | AlertKind::Confirm => Mood::Waiting,
                        AlertKind::Error => Mood::Error,
                        _ => Mood::Done,
                    };
                    // Played again from the start for each card.
                    self.big.update(cx, |m, _| {
                        m.set_mood(Mood::Idle);
                        m.set_mood(mood);
                    });
                    self.card = Some(Card {
                        seq,
                        alert,
                        together,
                        grew: None,
                        born: now,
                        gone: None,
                        layout: None,
                    });
                    self.card_hover.reset();
                    cx.notify();
                }
            }
        }
    }

    fn small_mood(&self) -> Mood {
        let has = |s: Status| self.feed.rows.iter().any(|r| r.status == s);
        match self.base {
            Phase::Sleeping => Mood::Sleeping,
            Phase::Idle | Phase::Alert => Mood::Idle,
            Phase::Working if self.call.is_some() => Mood::Thinking,
            Phase::Working
                if has(Status::Working) || !(has(Status::Waiting) || has(Status::Error)) =>
            {
                Mood::Working
            }
            Phase::Working if has(Status::Waiting) => Mood::Waiting,
            Phase::Working => Mood::Error,
            Phase::Speaking => Mood::Thinking,
            Phase::Listening => Mood::Waiting,
        }
    }

    fn go(&mut self, phase: Phase, base: Phase, cx: &mut Context<Self>) {
        self.phase = phase;
        self.base = base;
        let mood = self.small_mood();
        self.small.update(cx, |m, _| m.set_mood(mood));
        cx.notify();
    }

    fn dismiss(&mut self, cx: &mut Context<Self>) {
        self.alerts.dismiss(Instant::now());
        self.peek = false;
        if self.held == Some(Phase::Alert) {
            self.held = None;
        }
        cx.emit(IslandEvent::Dismissed);
        self.refresh(cx);
    }

    /// Whether the pointer is really on the card out, which still shows.
    fn card_is_hot(&self) -> bool {
        self.card
            .as_ref()
            .is_some_and(|c| c.gone.is_none() && self.card_hover.is_hot(c.seq))
    }

    /// Whether `seq` is the card out and its alert still the one in front:
    /// a melting card's buttons must not answer the next alert.
    fn showing(&self, seq: u64) -> bool {
        self.card
            .as_ref()
            .is_some_and(|c| c.seq == seq && c.gone.is_none())
            && self.alerts.front().is_some_and(|(n, _)| n == seq)
    }

    /// The card's "View": its session in front, and the card away.
    pub fn see(&mut self, cx: &mut Context<Self>) {
        if let Some((_, a)) = self
            .alerts
            .front()
            .filter(|(_, a)| a.kind != AlertKind::Confirm)
        {
            let key = a.key.clone();
            self.open(key, false, cx);
            self.dismiss(cx);
        }
    }

    /// A session's row on the card of several that finished: that one in
    /// front, and the card stays for the others.
    fn see_one(&mut self, key: SharedString, cx: &mut Context<Self>) {
        self.alerts.retain(Instant::now(), |a| a.key != key);
        self.open(key, false, cx);
        self.refresh(cx);
    }

    /// The card's "Later".
    pub fn later(&mut self, cx: &mut Context<Self>) {
        if let Some((_, a)) = self
            .alerts
            .front()
            .filter(|(_, a)| a.kind != AlertKind::Confirm)
        {
            cx.emit(IslandEvent::Later(a.key.clone()));
            self.dismiss(cx);
        }
    }

    /// A confirmation's "Approve" or "Deny".
    pub fn answer(&mut self, approve: bool, cx: &mut Context<Self>) {
        if approve && !self.approvable(Instant::now()) {
            return;
        }
        if let Some((_, a)) = self
            .alerts
            .front()
            .filter(|(_, a)| a.kind == AlertKind::Confirm)
        {
            cx.emit(IslandEvent::Answer {
                key: a.key.clone(),
                req: a.req.clone(),
                approve,
            });
            self.dismiss(cx);
        }
    }

    /// An answer clicked on the card of a session's request. What lets the
    /// agent go on counts only by `approvable`, like "Approve".
    fn reply(&mut self, answer: Answer, cx: &mut Context<Self>) {
        if answer != Answer::Reject && !self.approvable(Instant::now()) {
            return;
        }
        if let Some((_, a)) = self.alerts.front().filter(|(_, a)| a.ask.is_some()) {
            cx.emit(IslandEvent::Reply {
                key: a.key.clone(),
                req: a.req.clone(),
                answer,
            });
            self.dismiss(cx);
        }
    }

    /// A click on "Approve" is the user's only when the card has been up a
    /// moment and the pointer came to it after it appeared, not one already there.
    ///
    /// Several permissions often come one after the other, each card under the
    /// pointer that answered the last: there, moving it on the new card counts
    /// as coming to it.
    fn approvable(&self, now: Instant) -> bool {
        let front = self.confirm_front();
        let mut armed = self.armed;
        if let Some((seq, _, came)) = &mut armed
            && self.alerts.front().is_some_and(|(_, a)| a.ask.is_some())
        {
            *came |= self.card_hover.is_hot(*seq);
        }
        may_approve(armed, front, now)
    }

    /// The confirmation card out, once it is.
    fn confirm_front(&self) -> Option<u64> {
        self.card
            .as_ref()
            .filter(|c| c.alert.answerable() && self.showing(c.seq))
            .map(|c| c.seq)
    }

    /// Notes when a confirmation card shows up, and whether the pointer was on the island then.
    fn arm(&mut self, now: Instant) {
        self.armed = rearm(self.armed, self.confirm_front(), self.hovered, now);
    }

    fn open(&mut self, key: SharedString, row: bool, cx: &mut Context<Self>) {
        self.peek = false;
        cx.emit(if row {
            IslandEvent::OpenRow(key)
        } else {
            IslandEvent::Open(key)
        });
        cx.notify();
    }

    fn menu_picks(&self) -> Vec<MenuPick> {
        let moved = cfg!(windows) && crate::settings::read(|s| s.general.island_place.is_some());
        let mut picks = match &self.menu {
            Some(Menu::Hide) => MenuPick::hides(self.show),
            Some(Menu::Mute(row)) => MenuPick::mutes(row),
            _ => MenuPick::all(self.show, moved),
        };
        // At the bottom it opens under the pointer that asked for it: the way
        // to Arakun goes there, not the way to turn the island off.
        if self.up {
            picks.reverse();
        }
        picks
    }

    /// Opens the right-click menu in the island, or closes it. A card out
    /// goes back in first and drips again after.
    fn set_menu(&mut self, open: Option<Menu>, cx: &mut Context<Self>) {
        if self.menu == open {
            return;
        }
        #[cfg(windows)]
        {
            self.menu_waits = open
                .as_ref()
                .filter(|m| **m != Menu::Main)
                .map(|_| Instant::now());
        }
        self.menu = open;
        // Closed under the pointer, it must not turn into the list.
        self.peek = false;
        self.refresh(cx);
        cx.notify();
    }

    fn pick(&mut self, pick: MenuPick, cx: &mut Context<Self>) {
        if pick == MenuPick::Hide {
            self.set_menu(Some(Menu::Hide), cx);
            return;
        }
        if let MenuPick::Mute(how) = pick {
            if let Some(Menu::Mute(row)) = &self.menu {
                let (key, project) = (row.key.clone(), row.project.clone());
                self.change_muted(|all, now| mute::mute(all, &key, &project, how, now), cx);
            }
            self.back_out(cx);
            return;
        }
        self.set_menu(None, cx);
        #[cfg(windows)]
        if let MenuPick::HideFor(away) = pick {
            let until = away.until(crate::model::unix_now());
            keep_away(Some(until));
            self.set_away(until, cx);
        }
        // At once: with no app connected nobody else tells it.
        if let MenuPick::Show(show) = pick {
            self.show = show;
            self.refresh(cx);
        }
        #[cfg(windows)]
        if pick == MenuPick::Recenter {
            keep_place(None);
            self.go_home(cx);
        }
        cx.emit(IslandEvent::Menu(pick));
    }

    /// Out of a menu that came from another view, which is back.
    fn back_out(&mut self, cx: &mut Context<Self>) {
        let to = match self.menu {
            Some(Menu::Hide) => Some(Menu::Main),
            _ => None,
        };
        let listed = to.is_none();
        self.set_menu(to, cx);
        // The list, which the pointer was on.
        self.peek |= listed;
    }

    /// Changes what is muted, here and in the settings.
    fn change_muted(&mut self, f: impl Fn(&mut Vec<Muted>, u64), cx: &mut Context<Self>) {
        let now = crate::model::unix_now();
        f(&mut self.muted, now);
        let muted = self.muted.clone();
        if let Err(e) = crate::settings::change_now(|s| s.general.island_muted = muted) {
            eprintln!("arakun: island: could not save what is muted: {e}");
        }
        let all = self.muted.clone();
        let rows = self.feed.rows.clone();
        self.alerts.retain(Instant::now(), |a| {
            !mute::silences(&all, &a.key, project_of(&rows, &a.key), a.kind, now)
        });
        self.refresh(cx);
        cx.notify();
    }

    fn is_muted(&self, row: &Row) -> bool {
        !self.muted.is_empty()
            && mute::is_muted(
                &self.muted,
                &row.key,
                &row.project,
                crate::model::unix_now(),
            )
    }

    /// The bell of a row: how long to mute it, or hear from it again.
    fn mute_row(&mut self, row: &Row, cx: &mut Context<Self>) {
        if self.is_muted(row) {
            self.change_muted(|all, _| mute::unmute(all, &row.key, &row.project), cx);
        } else {
            self.set_menu(Some(Menu::Mute(row.clone())), cx);
        }
    }

    /// The answer to a row's "Stop what it is doing?".
    fn stop_row(&mut self, key: &SharedString, stop: bool, cx: &mut Context<Self>) {
        // The button that asks was there: a double click is no answer.
        if self
            .stopping
            .as_ref()
            .is_none_or(|(k, at)| k != key || at.elapsed() < STOP_AFTER)
        {
            return;
        }
        self.stopping = None;
        if stop {
            cx.emit(IslandEvent::Stop(key.clone()));
        }
        cx.notify();
    }

    /// Whether the open menu says something under its rows.
    fn menu_note(&self) -> bool {
        matches!(self.menu, Some(Menu::Mute(_)))
    }

    /// The menu waits for a pointer that opened it from under where it is.
    #[cfg(windows)]
    fn awaits_pointer(&self) -> bool {
        self.menu_waits.is_some_and(|at| at.elapsed() < MENU_WAITS)
    }

    fn target(&self) -> View {
        // A card out melts back in first.
        if !self.out && self.card.is_none() {
            return View::Hidden;
        }
        if self.menu.is_some() && self.card.is_none() {
            return View::Menu(self.menu_picks().len(), self.menu_note());
        }
        // What the user opened, a card, a call and a recording come before the line.
        let busy_with = self.pinned
            || self.card.is_some()
            || self.call.is_some()
            || self.recording.is_some()
            || self.held.is_some();
        if self.shrunk && !self.rested && !busy_with {
            return View::Line;
        }
        match self.base {
            // Working, in a call, is the assistant thinking.
            Phase::Speaking | Phase::Listening | Phase::Working
                if self.call.is_some() && !self.pinned =>
            {
                View::Call
            }
            // The list would grow over a card: it waits until the card is back in.
            _ if self.card.is_none()
                && ((self.hovered && self.peek) || self.pinned)
                && !self.feed.rows.is_empty() =>
            {
                list_view(&self.feed.rows)
            }
            // The bars take the dots' place and need more room than the raccoon
            // alone; a call or a voice phase keeps its own wave.
            Phase::Sleeping | Phase::Idle | Phase::Working if self.recording.is_some() => {
                View::Recording
            }
            Phase::Working => busy(&self.feed.rows),
            p => View::Compact(p),
        }
    }

    /// Moves the shape toward the current view; returns whether it still moves.
    fn step(&mut self, dt: f32) -> bool {
        let target = self.target();
        let (tw, th) = target.size(self.edge);
        if target != self.view {
            self.prev = Some((self.view, Instant::now()));
            self.view = target;
            self.from = ((self.w.x - tw).abs() + (self.h.x - th).abs()).max(1.);
            self.progress = 0.;
        }
        if self.still {
            // The old view would fade inside the snapped shape; drop it, even mid-fade.
            self.prev = None;
            self.w = Spring { x: tw, v: 0. };
            self.h = Spring { x: th, v: 0. };
        } else {
            self.w.step(tw, dt);
            self.h.step(th, dt);
        }
        let left = (self.w.x - tw).abs() + (self.h.x - th).abs();
        // Never back down: the overshoot must not dim the content again.
        self.progress = self.progress.max(1. - left / self.from);
        !(self.w.settled(tw) && self.h.settled(th))
    }

    /// How far the new content has faded in, in step with the shape.
    fn content_alpha(&self) -> f32 {
        smoothstep(0.4, 0.92, self.progress)
    }

    fn prev_alpha(&self) -> Option<(View, f32)> {
        let (v, at) = self.prev?;
        let a = 1. - at.elapsed().as_secs_f32() / 0.12;
        (a > 0. && drawn_as(v, &self.feed.rows, self.recording.is_some())).then_some((v, a))
    }

    /// The pointer came or went. Leaving waits `LEAVE_GRACE` first: a screenshot
    /// tool's overlay takes the pointer away the moment it opens, and the
    /// expanded island should still be there when the screen freezes.
    fn hover(&mut self, on: bool, cx: &mut Context<Self>) {
        #[cfg(windows)]
        if !on && self.awaits_pointer() {
            return;
        }
        if !on && let Some(a) = &mut self.armed {
            a.2 = true;
        }
        self.leaving += 1;
        if on || !self.hovered {
            self.set_hover(on, cx);
            return;
        }
        let ticket = self.leaving;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(LEAVE_GRACE).await;
            let _ = this.update(cx, |this, cx| {
                if this.leaving == ticket {
                    this.set_hover(false, cx);
                }
            });
        })
        .detach();
    }

    fn set_hover(&mut self, on: bool, cx: &mut Context<Self>) {
        if !on {
            // Leaving the window sends no leave to the card under the pointer.
            self.card_hover.reset();
        }
        if self.hovered != on {
            self.hovered = on;
            self.peek = true;
            self.stopping = None;
            #[cfg(windows)]
            if on {
                self.watch_leave(cx);
                self.watch_rest(cx);
            } else {
                self.rested = false;
            }
            if !on {
                self.set_menu(None, cx);
            }
            // Leaving a hiding island starts its grace.
            if self.call.is_some() || self.show == Show::Attention {
                self.refresh(cx);
            } else if self.alerts.front().is_some() && self.tick_asleep.replace(false) {
                let _ = self.tick_wake.unbounded_send(());
            }
            cx.notify();
        }
    }

    /// Brings a shrunk island back once the pointer has rested on it.
    #[cfg(windows)]
    fn watch_rest(&mut self, cx: &mut Context<Self>) {
        if !self.shrunk {
            return;
        }
        let ticket = self.leaving;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(REST_FOR).await;
            let _ = this.update(cx, |this, cx| {
                // Another pass of the pointer waits for its own.
                if this.hovered && this.leaving >= ticket && this.pointer_inside() {
                    this.rested = true;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Asks where the pointer is until it left. Windows tells GPUI when the
    /// pointer leaves a window, but GPUI passes no `MouseExitEvent` on there,
    /// so an island left quickly would stay open.
    #[cfg(windows)]
    fn watch_leave(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(POINTER_CHECK).await;
                let on = this.update(cx, |this, cx| {
                    let inside = this.pointer_inside();
                    if inside && this.menu_waits.is_some_and(|at| at.elapsed() > MENU_SETTLE) {
                        this.menu_waits = None;
                    }
                    let on = this.hovered && (inside || this.awaits_pointer());
                    if this.hovered && !on {
                        this.hover(false, cx);
                    }
                    on
                });
                if !on.unwrap_or(false) {
                    break;
                }
            }
        })
        .detach();
    }

    /// Draws the island at the size picked in Settings; `go_home` then gives
    /// its window that size.
    #[cfg(windows)]
    fn follow_size(&mut self, cx: &mut Context<Self>) {
        if !follow_size() {
            return;
        }
        self.small
            .update(cx, |m, cx| m.set_width(SMALL_W * zoom(), cx));
        self.big.update(cx, |m, cx| m.set_width(BIG_W * zoom(), cx));
        // Measured with the text at the old size.
        if let Some(card) = &mut self.card {
            card.layout = None;
        }
        // The same numbers, but other pixels.
        self.region = None;
        cx.notify();
    }

    /// Puts the window where it belongs, at its size, if it isn't. From a task of its
    /// own: Windows tells GPUI of the move while it happens, which must not be
    /// in the middle of an update.
    #[cfg(windows)]
    fn go_home(&mut self, cx: &mut Context<Self>) {
        let Some(window) = self.window else {
            return;
        };
        let up =
            crate::settings::read(|s| s.general.island_place.as_ref().is_some_and(|p| p.bottom));
        if self.up != up {
            self.up = up;
            self.region = None;
            cx.notify();
        }
        cx.spawn(async move |_, _| {
            // Twice: on a screen of another scale the window changes its size.
            for _ in 0..2 {
                let place = crate::settings::read(|s| s.general.island_place.clone());
                let (width, height) = win::sized(window, WIN_W * zoom(), WIN_H * zoom());
                let Some((left, top)) = win::home(place.as_ref(), (width, height)) else {
                    return;
                };
                let home = win::Frame {
                    left,
                    top,
                    width,
                    height,
                };
                if win::frame(window).is_none_or(|f| f == home) {
                    return;
                }
                win::put(window, home);
            }
        })
        .detach();
    }

    #[cfg(windows)]
    fn look_for_full_screen(&mut self, cx: &mut Context<Self>) {
        let front = self.window.map_or(win::Front::Less, win::front);
        let covered =
            crate::settings::island_hides_full_screen() && front == win::Front::FullScreen;
        let shrunk = crate::settings::island_shrinks() && front == win::Front::Maximized;
        if self.shrunk != shrunk {
            self.shrunk = shrunk;
            // Shrunk under the pointer, it stays until the pointer goes.
            self.rested = self.hovered;
            cx.notify();
        }
        if self.covered != covered {
            self.covered = covered;
            if covered {
                self.set_menu(None, cx);
            }
            self.refresh(cx);
            cx.notify();
        }
    }

    /// The button went down on the island: it follows the pointer until the
    /// button is let go, and stays on the nearer edge there, top or bottom. Let go without
    /// having moved, it was a click.
    #[cfg(windows)]
    fn press(&mut self, cx: &mut Context<Self>) {
        let (Some(window), Some(from)) = (self.window, win::cursor()) else {
            cx.emit(IslandEvent::Pressed);
            return;
        };
        cx.spawn(async move |this, cx| {
            let mut dragged = false;
            let mut at = from;
            while win::pressed() {
                at = win::cursor().unwrap_or(at);
                if !dragged && (at.0 - from.0).abs().max((at.1 - from.1).abs()) >= DRAG_FROM {
                    dragged = true;
                    if this
                        .update(cx, |island, cx| island.set_dragged(true, cx))
                        .is_err()
                    {
                        return;
                    }
                }
                if dragged && let Some(win::Frame { width, .. }) = win::frame(window) {
                    // Held by its middle, whatever the list it was picked up from.
                    let grip = width as f32 / WIN_W * COMPACT_H / 2.;
                    win::move_to(window, at.0 - width / 2, at.1 - grip as i32);
                }
                cx.background_executor().timer(DRAG_EVERY).await;
            }
            if dragged && let Some(win::Frame { width, .. }) = win::frame(window) {
                keep_place(win::dropped(at.0, at.1, width));
            }
            let _ = this.update(cx, |island, cx| {
                if dragged {
                    island.set_dragged(false, cx);
                    island.go_home(cx);
                } else {
                    cx.emit(IslandEvent::Pressed);
                }
            });
        })
        .detach();
    }

    /// While it follows the pointer the island floats, a pill off the edge.
    #[cfg(windows)]
    fn set_dragged(&mut self, on: bool, cx: &mut Context<Self>) {
        self.dragged = on;
        // Held by its top, whichever edge it leaves.
        self.up = false;
        self.region = None;
        self.peek = false;
        self.edge = if on {
            Edge::Pill {
                w: 0.,
                h: 0.,
                top: 0.,
            }
        } else {
            screen_edge()
        };
        cx.notify();
    }

    /// Whether the pointer is on the island or its card, as Windows says.
    /// True when it doesn't say.
    #[cfg(windows)]
    fn pointer_inside(&self) -> bool {
        let Some((x, y)) = self.window.and_then(win::pointer) else {
            return true;
        };
        let (x, y) = (x / zoom(), y / zoom());
        self.region.iter().flatten().any(|r| {
            let (x, y) = (x - r[0] as f32, y - r[1] as f32);
            x >= 0. && y >= 0. && x < r[2] as f32 && y < r[3] as f32
        })
    }

    /// A working agent's dot breathing, `phase` radians behind the others.
    /// Steady when motion is reduced.
    fn pulse(&self, t: f32, phase: f32) -> f32 {
        if self.still {
            1.
        } else {
            0.75 + 0.25 * (t * TAU / 1.6 + phase).sin()
        }
    }

    /// How opaque a dot is at `t`: a waiting agent's dot blinks, deeper and
    /// faster than the breathing, so the one that needs the user stands out
    /// among the busy ones. Steady when motion is reduced.
    fn dot_alpha(&self, status: Status, t: f32, phase: f32) -> f32 {
        match status {
            Status::Working => self.pulse(t, phase),
            Status::Waiting if !self.still => 0.6 + 0.4 * (t * TAU / 0.9).sin(),
            _ => 1.,
        }
    }

    fn compact(&self, phase: Phase, t: f32) -> gpui::AnyElement {
        let right = match phase {
            Phase::Sleeping | Phase::Idle => div().into_any_element(),
            Phase::Alert => div()
                .size(px(5.))
                .rounded_full()
                .bg(hsla(0., 0., 1., 0.22))
                .into_any_element(),
            Phase::Working => {
                let (dots, more) = dots(&self.feed.rows);
                div()
                    .flex()
                    .items_center()
                    .gap(px(DOT_GAP))
                    .children(dots.into_iter().enumerate().map(|(i, s)| {
                        let pulse = self.dot_alpha(s, t, i as f32);
                        div()
                            .size(px(DOT))
                            .rounded_full()
                            .bg(s.color().opacity(pulse))
                    }))
                    .when(more > 0, |d| {
                        d.child(
                            div()
                                .font_family(theme::FONT_MONO)
                                .text_size(px(MORE_SIZE))
                                .text_color(hsla(0., 0., 1., 0.5))
                                .child(format!("+{more}")),
                        )
                    })
                    .into_any_element()
            }
            Phase::Speaking => wave(t, false, None),
            Phase::Listening => wave(t, true, None),
        };
        // Recording shows over whatever the agents do; a call keeps its own wave.
        let right = match &self.recording {
            Some((_, shown)) if !matches!(phase, Phase::Speaking | Phase::Listening) => {
                bars(t, REC_GREEN, 1., Some(*shown), REC_BARS)
            }
            _ => right,
        };
        let label = match phase {
            Phase::Speaking => Some(("Arakun".into(), hsla(0., 0., 1., 0.55))),
            Phase::Listening => Some((crate::t!("island-listening"), theme::accent().opacity(0.7))),
            _ => None,
        };
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_between()
            .pl(px(CONTENT_X))
            .pr(px(PAD_R))
            .child(div().when_some(label, |d, (text, color)| {
                d.text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(color)
                    .child(text)
            }))
            .child(right)
            .into_any_element()
    }

    /// What the card asks about: a permission's command, or a question's choices.
    fn ask_box(
        &self,
        a: &Alert,
        seq: u64,
        layout: &CardLayout,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let tint = |a: f32| hsla(0., 0., 1., a);
        Some(match a.ask.as_ref()? {
            Ask::Choices(_) if !layout.whole => return None,
            Ask::Permission(what) => div()
                .flex_none()
                .h(px(layout.ask_h))
                .p(px(CODE_PAD))
                .rounded(px(ROW_RADIUS))
                .bg(tint(0.07))
                .font_family(theme::FONT_MONO)
                .text_size(px(CODE_SIZE))
                .line_height(px(BODY_LH))
                .text_color(tint(0.86))
                .line_clamp(CODE_LINES)
                .text_ellipsis()
                .child(what.clone())
                .into_any_element(),
            Ask::Choices(all) => div()
                .flex_none()
                .flex()
                .flex_col()
                .gap(px(CHOICE_GAP))
                .children(all.iter().enumerate().map(|(i, choice)| {
                    div()
                        .id(("choice", i))
                        .role(gpui::Role::Button)
                        .aria_label(choice.clone())
                        .h(px(CHOICE_H))
                        .px(px(12.))
                        .flex()
                        .items_center()
                        .gap(px(11.))
                        .rounded(px(ROW_RADIUS))
                        .bg(tint(0.07))
                        .hover(|s| s.bg(tint(0.15)))
                        .text_size(px(BODY_SIZE))
                        .text_color(gpui::white())
                        .child(
                            div()
                                .font_family(theme::FONT_MONO)
                                .text_size(px(MORE_SIZE))
                                .text_color(tint(0.45))
                                .child((i + 1).to_string()),
                        )
                        .child(div().min_w_0().truncate().child(choice.clone()))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                if this.showing(seq) {
                                    this.reply(Answer::Choice(i), cx);
                                }
                            }),
                        )
                }))
                .into_any_element(),
        })
    }

    /// The sessions of a card about several that finished, each one a way to it.
    fn finished_rows(
        &self,
        all: &[Finished],
        seq: u64,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let dim = |a: f32| hsla(0., 0., 1., a);
        div()
            .flex_none()
            .flex()
            .flex_col()
            .mx(px(-(18. - ROW_INSET)))
            .children(all.iter().take(MAX_ROWS).enumerate().map(|(i, f)| {
                let key = f.key.clone();
                let minutes = f.at.elapsed().as_secs() / 60;
                div()
                    .id(("finished", i))
                    .role(gpui::Role::Button)
                    .aria_label(f.name.clone())
                    .h(px(ROW_H))
                    .px(px(18.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .rounded(px(ROW_RADIUS))
                    .cursor_pointer()
                    .hover(|s| s.bg(dim(ROW_HOVER)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            if this.showing(seq) && this.card_hover.is_hot(seq) {
                                this.see_one(key.clone(), cx);
                            }
                        }),
                    )
                    .child(
                        gpui::svg()
                            .flex_none()
                            .path("icons/tick02.svg")
                            .size(px(13.))
                            .text_color(Status::Working.color()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .max_w(px(190.))
                            .truncate()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(gpui::white())
                            .child(f.name.clone()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.))
                            .text_color(dim(0.5))
                            .child(f.says.clone()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .font_family(theme::FONT_MONO)
                            .text_size(px(11.))
                            .text_color(dim(0.4))
                            .child(crate::t!("island-finished-ago", minutes = minutes)),
                    )
            }))
            .into_any_element()
    }

    /// What the card says: the raccoon or a badge, the title (up to two lines)
    /// and the text (up to four), and its buttons. Laid out at the card's full
    /// width, from its top down to its bottom as it is now (still growing or
    /// shrinking), so the buttons stay on it.
    fn card_content(
        &self,
        card: &Card,
        layout: &CardLayout,
        top: f32,
        h: f32,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let a = &card.alert;
        let session = a.kind.session();
        let confirm = a.kind == AlertKind::Confirm;
        let answerable = a.answerable();
        let several = !card.together.is_empty();
        let seq = card.seq;
        // The action is a white pill with an arrow, the way out a quiet word
        // beside it: the eye lands on what the card is for.
        let primary = |label: SharedString| {
            div()
                .id("primary")
                .h(px(BUTTON_H))
                .pl(px(13.))
                .pr(px(if a.ask.is_some() { 13. } else { 10. }))
                .flex()
                .items_center()
                .gap(px(5.))
                .rounded_full()
                .bg(gpui::white())
                .hover(|s| s.bg(hsla(0., 0., 0.86, 1.)))
                .text_size(px(12.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(gpui::black())
                .child(label)
                // "Allow" leads nowhere.
                .when(a.ask.is_none(), |d| {
                    d.child(
                        gpui::svg()
                            .path("icons/arrow-right01.svg")
                            .size(px(13.))
                            .text_color(gpui::black()),
                    )
                })
        };
        let quiet = |label: SharedString| {
            div()
                .id(label.clone())
                .h(px(BUTTON_H))
                .px(px(11.))
                .flex()
                .items_center()
                .rounded_full()
                .hover(|s| s.bg(hsla(0., 0., 1., 0.1)))
                .text_size(px(12.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(hsla(0., 0., 1., 0.62))
                .child(label)
        };
        let face = if session {
            div()
                .flex_none()
                .w(px(BIG_W))
                .child(self.big.clone())
                .into_any_element()
        } else if !a.image.is_empty() {
            avatar(a).into_any_element()
        } else if !a.brand.is_empty() {
            brand_face(&a.brand).into_any_element()
        } else {
            badge(a.kind).into_any_element()
        };
        let room = layout.w - CardLayout::text_x(a) - 18.;
        let title = div()
            .w(px(room))
            .text_size(px(TITLE_SIZE))
            .line_height(px(TITLE_LH))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(gpui::white())
            .line_clamp(TITLE_LINES)
            .text_ellipsis()
            .child(layout.title.clone());
        let body = div()
            .w(px(room))
            .text_size(px(BODY_SIZE))
            .line_height(px(BODY_LH))
            .text_color(hsla(0., 0., 1., 0.66))
            .line_clamp(body_most(a))
            .text_ellipsis()
            .child(layout.body.clone());
        let text = div()
            .flex()
            .flex_col()
            .when(!layout.pill && layout.body_lines > 0, |d| d.gap(px(3.)))
            .child(title)
            .when(layout.body_lines > 0, |d| d.child(body));
        // Under the text, not in the far corner, so the card has no empty
        // stretch at the bottom left.
        let indent = CardLayout::text_x(a) - if session { 18. } else { 14. };
        let hot = self.card_hover.is_hot(seq);
        let buttons = (a.buttons() && (answerable || hot)).then(|| {
            div()
                .flex()
                .items_center()
                .when(confirm, |d| d.pl(px(indent)))
                .gap(px(4.))
                .when(a.ask.is_some(), |d| d.justify_end())
                .children(
                    card_buttons(a, layout.whole)
                        .into_iter()
                        // Each of several has its row to open it.
                        .filter(|(_, press)| !several || *press == Press::Later)
                        .map(|(label, press)| {
                            let pill = if press.is_action() {
                                primary(label)
                            } else {
                                quiet(label)
                            };
                            pill.on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    if this.showing(seq) {
                                        match press {
                                            Press::Confirm(approve) => this.answer(approve, cx),
                                            Press::Reply(answer) => this.reply(answer, cx),
                                            Press::See | Press::Open => this.see(cx),
                                            Press::Later => this.later(cx),
                                        }
                                    }
                                }),
                            )
                        }),
                )
        });
        div()
            .absolute()
            .left(px(WIN_W / 2. - layout.w / 2.))
            .top(px(top))
            .w(px(layout.w))
            .h(px(h))
            .flex()
            .flex_col()
            .when(layout.pill, |d| d.justify_center())
            .when(!layout.pill, |d| {
                d.justify_between().pt(px(14.)).pb(px(14.))
            })
            .pl(px(if session { 18. } else { 14. }))
            .pr(px(18.))
            .id(("card", seq as usize))
            .on_hover(cx.listener(move |this, on: &bool, _, cx| {
                if !*on && this.card_hover.reset() {
                    cx.notify();
                }
            }))
            // Hot only after the pointer moves on the card, and not in the
            // card's first moments, when it may have just dropped under it.
            .on_mouse_move(cx.listener(move |this, ev: &gpui::MouseMoveEvent, _, cx| {
                let settled = this.card.as_ref().is_some_and(|c| {
                    c.seq == seq && c.gone.is_none() && c.born.elapsed() > CARD_SETTLE
                });
                if this.card_hover.moved(seq, ev.position, settled) {
                    cx.notify();
                }
            }))
            // A click anywhere on a notice opens what it is about, like "View".
            .when(a.buttons() && !answerable && !several, |d| {
                d.cursor_pointer().on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        // Only a pointer that came to the card opens it; a
                        // click meant for the window below does nothing.
                        if this.showing(seq) && this.card_hover.is_hot(seq) {
                            this.see(cx)
                        }
                    }),
                )
            })
            .child(
                div()
                    .flex()
                    .gap(px(12.))
                    // A notice's picture sits centered on its text; the raccoon
                    // of a session card stays at the top.
                    .when(layout.pill || !session, |d| d.items_center())
                    .child(face)
                    .child(text),
            )
            .children(self.ask_box(a, seq, layout, cx))
            .when(several, |d| {
                d.child(self.finished_rows(&card.together, seq, cx))
            })
            .map(|d| match buttons {
                Some(row) if answerable => d.child(row),
                Some(row) if several => {
                    d.child(div().absolute().top(px(14.)).right(px(14.)).child(row))
                }
                // Over the end of the text, which fades into the card's black.
                Some(row) => d.child(
                    div()
                        .absolute()
                        .top_0()
                        .right_0()
                        .h_full()
                        .flex()
                        .items_center()
                        .pl(px(44.))
                        .pr(px(14.))
                        .rounded_r(px(layout.h.min(28.)))
                        .bg(gpui::linear_gradient(
                            90.,
                            gpui::linear_color_stop(gpui::black().opacity(0.), 0.),
                            gpui::linear_color_stop(gpui::black(), 0.3),
                        ))
                        // The buttons slide in from the right edge as they fade
                        // in, like a phone notification's actions on a swipe.
                        .child(
                            row.with_animation(
                                ("card-actions", seq as usize),
                                gpui::Animation::new(Duration::from_millis(280))
                                    .with_easing(gpui::ease_out_quint()),
                                |el, t| el.opacity(t).mr(px(-(1. - t) * 22.)),
                            ),
                        )
                        .with_animation(
                            ("card-actions-fade", seq as usize),
                            gpui::Animation::new(Duration::from_millis(180)),
                            |el, t| el.opacity(t),
                        ),
                ),
                None => d,
            })
            .into_any_element()
    }

    fn list(&self, t: f32, cx: &mut Context<Self>) -> gpui::AnyElement {
        let dim = hsla(0., 0., 1., 0.5);
        let n = self.feed.rows.len();
        // The last row sits ROW_INSET in from the island's bottom corners: its
        // highlight's bottom corners follow them, concentric (the island's
        // radius less the inset). `row_box` paints it.
        let all = listed(&self.feed.rows);
        let shown = all.len();
        let grouped = all.iter().any(|(_, head)| head.is_some());
        let (w, h) = list_view(&self.feed.rows).size(self.edge);
        let last_radius = if self.up {
            // The round corners are at the other end.
            ROW_RADIUS
        } else {
            (bottom_radius(self.edge, w, h) - ROW_INSET).clamp(ROW_RADIUS, ROW_H - ROW_RADIUS)
        };
        let head = div()
            .h(px(HEAD_H))
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .pl(px(14. + SMALL_W + 10.))
            .pr(px(18.))
            .child(
                div()
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(gpui::white())
                    .child(crate::t!("island-agents", count = n)),
            )
            .when_some(self.feed.today.clone(), |d, today| {
                d.child(
                    div()
                        .font_family(theme::FONT_MONO)
                        .text_size(px(11.5))
                        .text_color(dim)
                        .child(crate::t!("island-spent-today", cost = today.as_ref())),
                )
            });
        let rows = all.into_iter().enumerate().flat_map(|(i, (a, project))| {
            let pulse = self.dot_alpha(a.status, t, 0.);
            let key = a.key.clone();
            let last = i + 1 == shown;
            let named = !a.name.is_empty();
            let muted = self.is_muted(a);
            let asks = a.stops && self.stopping.as_ref().is_some_and(|(k, _)| *k == a.key);
            let (name, mut beside) = a.words(self.row_hover == Some(i));
            // An agent outside Arakun says its project itself.
            if grouped && let Some(rest) = beside.strip_prefix(a.project.as_ref()) {
                beside = rest.strip_prefix(" · ").unwrap_or(rest).to_string().into();
            }
            if asks {
                beside = crate::t!("island-stop-ask");
            }
            let heading = project.map(|name| {
                div()
                    .flex_none()
                    .h(px(GROUP_H))
                    .px(px(18.))
                    .flex()
                    .items_center()
                    .text_size(px(11.))
                    .text_color(dim)
                    .child(div().truncate().child(name))
                    .into_any_element()
            });
            let row = self
                .row_box("row", i, last, last_radius, cx)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.open(key.clone(), true, cx);
                    }),
                )
                .child(
                    div()
                        .flex_none()
                        .size(px(7.))
                        .rounded_full()
                        .bg(a.status.color().opacity(pulse)),
                )
                .child(
                    div()
                        .flex_none()
                        .min_w(px(64.))
                        .max_w(px(if named { 210. } else { 130. }))
                        .truncate()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(gpui::white())
                        .child(name),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(12.))
                        .text_color(dim)
                        .truncate()
                        .child(beside),
                )
                .map(|d| {
                    // What can be done with it takes the place of its times.
                    if asks {
                        d.child(stop_answers(a, cx))
                    } else if cfg!(windows) && self.row_hover == Some(i) {
                        d.child(self.row_buttons(a, muted, cx))
                    } else {
                        d.when(muted, |d| {
                            d.child(
                                gpui::svg()
                                    .flex_none()
                                    .path("icons/notification-off01.svg")
                                    .size(px(13.))
                                    .text_color(hsla(0., 0., 1., 0.4)),
                            )
                        })
                        .child(
                            div()
                                .flex_none()
                                .font_family(theme::FONT_MONO)
                                .text_size(px(11.))
                                .text_color(hsla(0., 0., 1., 0.4))
                                .child(a.elapsed.clone()),
                        )
                        .child(
                            div()
                                .flex_none()
                                .w(px(40.))
                                .flex()
                                .justify_end()
                                .font_family(theme::FONT_MONO)
                                .text_size(px(11.))
                                .text_color(hsla(0., 0., 1., 0.75))
                                .child(a.cost.clone()),
                        )
                    }
                });
            heading.into_iter().chain([row.into_any_element()])
        });
        div()
            .size_full()
            .flex()
            .flex_col()
            .font_sans()
            .child(head)
            .children(rows)
            .into_any_element()
    }

    /// What can be done with a session from its row, under the pointer.
    fn row_buttons(&self, row: &Row, muted: bool, cx: &mut Context<Self>) -> gpui::AnyElement {
        let (icon, label) = if muted {
            (
                "icons/notification-off01.svg",
                crate::t!("island-row-unmute"),
            )
        } else {
            ("icons/notification01.svg", crate::t!("island-row-mute"))
        };
        let of = row.clone();
        div()
            .flex_none()
            .flex()
            .gap(px(8.))
            .child(row_button("mute", icon, label).on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.mute_row(&of, cx);
                }),
            ))
            .when(row.stops, |d| {
                let key = row.key.clone();
                d.child(
                    row_button("stop", "icons/square.svg", crate::t!("island-row-stop"))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.stopping = Some((key.clone(), Instant::now()));
                                cx.notify();
                            }),
                        ),
                )
            })
            .into_any_element()
    }

    /// The right-click menu, with the list's head and rows.
    fn menu_rows(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let picks = self.menu_picks();
        let n = picks.len();
        let noted = self.menu_note();
        let project = match &self.menu {
            Some(Menu::Mute(row)) => row.project.clone(),
            _ => SharedString::default(),
        };
        let (w, h) = View::Menu(n, noted).size(self.edge);
        let last_radius = if self.up || noted {
            // The round corners are at the other end.
            ROW_RADIUS
        } else {
            (bottom_radius(self.edge, w, h) - ROW_INSET).clamp(ROW_RADIUS, ROW_H - ROW_RADIUS)
        };
        let dim = hsla(0., 0., 1., 0.5);
        let title = match &self.menu {
            Some(Menu::Hide) => crate::t!("island-menu-hide-title"),
            Some(Menu::Mute(row)) => {
                let (name, _) = row.words(false);
                crate::t!("island-mute-title", session = name.as_ref())
            }
            _ => crate::t!("settings-row-island-title"),
        };
        div()
            .id("island-menu")
            .role(gpui::Role::Menu)
            .aria_label(title.clone())
            .size_full()
            .flex()
            .flex_col()
            .font_sans()
            .child(
                div()
                    .h(px(HEAD_H))
                    .flex_none()
                    .flex()
                    .items_center()
                    .pl(px(14. + SMALL_W + 10.))
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(gpui::white())
                    .when(self.inner_menu(), |d| d.child(self.back(cx)).pl(px(8.)))
                    .child(div().min_w_0().truncate().child(title)),
            )
            .children(picks.into_iter().enumerate().map(|(i, pick)| {
                let last = i + 1 == n;
                self.row_box("menu", i, last, last_radius, cx)
                    .role(gpui::Role::MenuItem)
                    .aria_label(pick.label(&project))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.pick(pick, cx);
                        }),
                    )
                    .child(
                        gpui::svg()
                            .flex_none()
                            .path(pick.icon())
                            .size(px(15.))
                            .text_color(hsla(0., 0., 1., 0.7)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.5))
                            .text_color(gpui::white())
                            .child(pick.label(&project)),
                    )
                    .when_some(pick.hint(), |d, hint| {
                        d.child(
                            div()
                                .flex_none()
                                .text_size(px(11.))
                                .text_color(dim)
                                .child(hint),
                        )
                    })
            }))
            .when(noted, |d| {
                d.child(
                    div()
                        .mx(px(18.))
                        .mt(px(8.))
                        .pt(px(9.))
                        .border_t_1()
                        .border_color(hsla(0., 0., 1., 0.12))
                        .text_size(px(11.5))
                        .text_color(dim)
                        .truncate()
                        .child(crate::t!("island-mute-note")),
                )
            })
            .into_any_element()
    }

    /// The menu's rows are those of one of its entries, with a way back where
    /// the raccoon is.
    fn inner_menu(&self) -> bool {
        self.menu.as_ref().is_some_and(|m| *m != Menu::Main)
    }

    fn back(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("island-menu-back")
            .role(gpui::Role::Button)
            .aria_label(crate::t!("island-menu-back"))
            .size(px(28.))
            .mr(px(2.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(ROW_RADIUS))
            .hover(|s| s.bg(hsla(0., 0., 1., ROW_HOVER)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.back_out(cx);
                }),
            )
            .child(
                gpui::svg()
                    .path("icons/arrow-left01.svg")
                    .size(px(15.))
                    .text_color(hsla(0., 0., 1., 0.7)),
            )
    }

    /// A row's box with its highlight. The last one's bottom corners follow
    /// the island's: GPUI rounds a box's corner to at most half its height,
    /// too flat here, so that highlight is a painted path.
    fn row_box(
        &self,
        id: &'static str,
        i: usize,
        last: bool,
        last_radius: f32,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let last_hover = self.row_hover == Some(i);
        div()
            .id((id, i))
            .on_hover(cx.listener(move |this, on: &bool, _, cx| {
                let row = on.then_some(i);
                if *on || this.row_hover == Some(i) {
                    this.row_hover = row;
                    cx.notify();
                }
            }))
            .relative()
            .h(px(ROW_H))
            .mx(px(ROW_INSET))
            .px(px(12.))
            .flex()
            .items_center()
            .gap(px(10.))
            .when(!last, |d| {
                d.rounded(px(ROW_RADIUS))
                    .hover(|s| s.bg(hsla(0., 0., 1., ROW_HOVER)))
            })
            .when(last, |d| {
                d.when(last_hover, |d| {
                    d.child(
                        canvas(
                            |_, _, _| (),
                            move |b, _, window, _| {
                                if let Ok(path) = row_shape(b, ROW_RADIUS, last_radius).build() {
                                    window.paint_path(path, hsla(0., 0., 1., ROW_HOVER));
                                }
                            },
                        )
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full(),
                    )
                })
            })
    }

    /// The call: who has the turn and its waveform, the user's last words
    /// (their end, as they come) and the sentence the assistant is saying.
    fn call_card(&self, t: f32) -> gpui::AnyElement {
        let Some(c) = &self.call else {
            return div().into_any_element();
        };
        let listening = c.phase == Phase::Listening;
        let (label, color) = match c.phase {
            Phase::Listening => (crate::t!("island-listening"), theme::accent().opacity(0.8)),
            Phase::Working => (crate::t!("island-thinking"), hsla(0., 0., 1., 0.45)),
            _ => ("Arakun".into(), hsla(0., 0., 1., 0.6)),
        };
        let head = div()
            .h(px(HEAD_H))
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .pl(px(12. + SMALL_W + 10.))
            .pr(px(16.))
            .child(
                div()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(color)
                    .child(label),
            )
            .child(wave(t, listening, Some(c.shown)));
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(head)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .px(px(18.))
                    .min_w_0()
                    .child(
                        div()
                            .h(px(17.))
                            .text_size(px(12.))
                            .text_color(hsla(0., 0., 1., 0.5))
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .text_ellipsis_start()
                            .child(c.user.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(13.))
                            .line_height(px(17.))
                            .text_color(gpui::white())
                            .line_clamp(2)
                            .child(c.assistant.clone()),
                    ),
            )
            .into_any_element()
    }

    fn content(&self, view: View, t: f32, cx: &mut Context<Self>) -> gpui::AnyElement {
        match view {
            View::Compact(p) => self.compact(p, t),
            View::Busy(..) => self.compact(Phase::Working, t),
            // Any phase but a voice one shows the bars while recording.
            View::Recording => self.compact(Phase::Idle, t),
            View::List(..) => self.list(t, cx),
            View::Call => self.call_card(t),
            View::Menu(..) => self.menu_rows(cx),
            View::Hidden | View::Line => div().into_any_element(),
        }
    }
}

/// The two answers to a row's "Stop what it is doing?".
fn stop_answers(row: &Row, cx: &mut Context<Island>) -> gpui::AnyElement {
    let answer = |id, label: SharedString, stop: bool| {
        div()
            .id(id)
            .role(gpui::Role::Button)
            .aria_label(label.clone())
            .h(px(24.))
            .px(px(12.))
            .flex()
            .items_center()
            .rounded_full()
            .text_size(px(12.))
            .map(|d| {
                if stop {
                    d.bg(gpui::white())
                        .hover(|s| s.bg(hsla(0., 0., 0.86, 1.)))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(gpui::black())
                } else {
                    d.hover(|s| s.bg(hsla(0., 0., 1., 0.1)))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(hsla(0., 0., 1., 0.62))
                }
            })
            .child(label)
    };
    let mut answers = div().flex_none().flex().gap(px(4.));
    for (id, label, stop) in [
        ("stop-no", crate::t!("island-stop-no"), false),
        ("stop-yes", crate::t!("island-stop-yes"), true),
    ] {
        let key = row.key.clone();
        answers = answers.child(answer(id, label, stop).on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.stop_row(&key, stop, cx);
            }),
        ));
    }
    answers.into_any_element()
}

/// A round button at the end of a list row.
fn row_button(
    id: &'static str,
    icon: &'static str,
    label: SharedString,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .role(gpui::Role::Button)
        .aria_label(label)
        .size(px(24.))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(hsla(0., 0., 1., 0.08))
        .hover(|s| s.bg(hsla(0., 0., 1., 0.2)))
        .child(
            gpui::svg()
                .path(icon)
                .size(px(13.))
                .text_color(hsla(0., 0., 1., 0.85)),
        )
}

/// Audio bars, each an envelope of a few slow sines so they roll like a voice.
/// With a live `level`, a call's: they rise with the voice and rest low in silence.
/// The recording wave's green.
const REC_GREEN: gpui::Hsla = gpui::Hsla {
    h: 142. / 360.,
    s: 0.7,
    l: 0.5,
    a: 1.,
};

fn wave(t: f32, listening: bool, level: Option<f32>) -> gpui::AnyElement {
    let color = if listening {
        theme::accent()
    } else {
        gpui::white()
    };
    let speed = if listening { 0.8 } else { 1.25 };
    bars(t, color, speed, level, 14)
}

/// `n` bars moving like a voice; with `level`, as loud as it.
fn bars(t: f32, color: gpui::Hsla, speed: f32, level: Option<f32>, n: usize) -> gpui::AnyElement {
    div()
        .h(px(BARS_H))
        .flex()
        .items_center()
        .gap(px(BAR_GAP))
        .children((0..n).map(|i| {
            let x = i as f32 / (n - 1) as f32;
            let s = t * speed;
            let v = 0.5
                + 0.22 * (s * 7.1 + x * 5.3).sin()
                + 0.18 * (s * 11.3 - x * 9.7).sin()
                + 0.1 * (s * 17.9 + x * 13.1).sin();
            // Taper toward both ends, and breathe as a whole.
            let env = (x * std::f32::consts::PI).sin().powf(0.45) * (0.8 + 0.2 * (s * 2.3).sin());
            // With a real level, silence is flat bars: no made-up motion when
            // nobody talks. Without one (a phase shown, not measured) it just moves.
            let gain = level.map_or(1.25, |l| if l < 0.03 { 0. } else { 1.6 * l });
            let h = 3. + 17. * (v * env * gain).clamp(0., 1.);
            div().w(px(BAR_W)).h(px(h)).rounded_full().bg(color)
        }))
        .into_any_element()
}

/// `ARAKUN_ISLAND_PASSTHROUGH=1`: a test island that clicks go through, so
/// the user's clicks on their own island don't land on it.
fn passthrough() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| crate::env_flag::on("ARAKUN_ISLAND_PASSTHROUGH"))
}

fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0., 1.);
    t * t * (3. - 2. * t)
}

/// The radius a floating island's top corners have at most: at rest it is a
/// pill, its ends half its height.
const PILL_R: f32 = 20.;

fn top_radius(h: f32) -> f32 {
    (h / 2.).min(PILL_R)
}

/// A box with `top` and `bottom` corner radii, filling `b`. Unlike a div's
/// rounding, a radius is not cut to half the box's height.
fn row_shape(b: Bounds<Pixels>, top: f32, bottom: f32) -> PathBuilder {
    let (x0, y0) = (unpx(b.origin.x), unpx(b.origin.y));
    let (x1, y1) = (x0 + unpx(b.size.width), y0 + unpx(b.size.height));
    let p = |x: f32, y: f32| point(px(x), px(y));
    let arc =
        |pb: &mut PathBuilder, r: f32, to| pb.arc_to(point(px(r), px(r)), px(0.), false, true, to);
    let mut pb = PathBuilder::fill();
    pb.move_to(p(x0 + top, y0));
    pb.line_to(p(x1 - top, y0));
    arc(&mut pb, top, p(x1, y0 + top));
    pb.line_to(p(x1, y1 - bottom));
    arc(&mut pb, bottom, p(x1 - bottom, y1));
    pb.line_to(p(x0 + bottom, y1));
    arc(&mut pb, bottom, p(x0, y1 - bottom));
    pb.line_to(p(x0, y0 + top));
    arc(&mut pb, top, p(x0 + top, y0));
    pb.close();
    pb
}

/// The radius of the island's bottom corners at this size.
fn bottom_radius(edge: Edge, w: f32, h: f32) -> f32 {
    let r = (12. + (h - 32.) * 0.2).clamp(11., 30.);
    if edge.floating() {
        let top = top_radius(h);
        r.max(top).min(h - top).min(w / 2.)
    } else {
        r.min(h - SHOULDER.min(h / 2.)).min(w / 2.)
    }
}

/// Where the shapes are drawn from: the left end of the edge the island hangs
/// from. Their measures go away from that edge, which on the bottom one is up.
#[derive(Clone, Copy)]
struct Ground {
    o: Point<Pixels>,
    up: bool,
}

impl Ground {
    fn at(self, x: f32, y: f32) -> Point<Pixels> {
        let y = if self.up { -y } else { y };
        point(self.o.x + px(x), self.o.y + px(y))
    }

    /// The way an arc turns, which a mirrored shape swaps.
    fn sweep(self, sweep: bool) -> bool {
        sweep != self.up
    }
}

/// The island on `b`. `bow` pushes the middle of its far edge out (in when
/// negative).
fn shape(b: Ground, edge: Edge, w: f32, h: f32, bow: f32, window: &mut Window) {
    if edge.floating() {
        pill(b, edge, w, h, bow, window);
    } else {
        hung(b, edge, w, h, bow, window);
    }
}

/// The island on a plain edge or a notch: concave shoulders flaring into the
/// top edge, straight sides, rounded bottom corners that grow with the height.
fn hung(b: Ground, edge: Edge, w: f32, h: f32, bow: f32, window: &mut Window) {
    let p = |x: f32, y: f32| b.at(x, y);
    let (x0, x1) = (WIN_W / 2. - w / 2., WIN_W / 2. + w / 2.);
    let s = SHOULDER.min(h / 2.);
    let r = bottom_radius(edge, w, h);
    let arc = |pb: &mut PathBuilder, rad: f32, sweep: bool, to| {
        pb.arc_to(point(px(rad), px(rad)), px(0.), false, b.sweep(sweep), to)
    };

    let mut fill = PathBuilder::fill();
    fill.move_to(p(x0 - s, 0.));
    fill.line_to(p(x1 + s, 0.));
    arc(&mut fill, s, false, p(x1, s));
    fill.line_to(p(x1, h - r));
    arc(&mut fill, r, true, p(x1 - r, h));
    bowed(&mut fill, &p, x1 - r, x0 + r, h, bow);
    arc(&mut fill, r, true, p(x0, h - r));
    fill.line_to(p(x0, s));
    arc(&mut fill, s, false, p(x0 - s, 0.));
    fill.close();
    if let Ok(path) = fill.build() {
        window.paint_path(path, gpui::black());
    }

    // A hairline along the sides and bottom, just inside the black.
    let i = 0.5;
    let mut line = PathBuilder::stroke(px(1.));
    line.move_to(p(x0 + i, s + 2.));
    line.line_to(p(x0 + i, h - r));
    arc(&mut line, r - i, false, p(x0 + r, h - i));
    bowed(&mut line, &p, x0 + r, x1 - r, h - i, bow);
    arc(&mut line, r - i, false, p(x1 - i, h - r));
    line.line_to(p(x1 - i, s + 2.));
    if let Ok(path) = line.build() {
        window.paint_path(path, hsla(0., 0., 1., 0.06));
    }
}

/// The island around a screen's own Dynamic Island: it floats under the top
/// edge like that one, round all the way, and its hairline goes all around.
fn pill(b: Ground, edge: Edge, w: f32, h: f32, bow: f32, window: &mut Window) {
    let p = |x: f32, y: f32| b.at(WIN_W / 2. + x, y);
    let arc = |pb: &mut PathBuilder, rad: f32, to| {
        pb.arc_to(point(px(rad), px(rad)), px(0.), false, b.sweep(true), to)
    };
    let (top, bottom) = (top_radius(h), bottom_radius(edge, w, h));
    let outline = |pb: &mut PathBuilder, i: f32| {
        let (x0, x1, y0, y1) = (-w / 2. + i, w / 2. - i, i, h - i);
        let (rt, rb) = ((top - i).max(0.), (bottom - i).max(0.));
        pb.move_to(p(x0 + rt, y0));
        pb.line_to(p(x1 - rt, y0));
        arc(pb, rt, p(x1, y0 + rt));
        pb.line_to(p(x1, y1 - rb));
        arc(pb, rb, p(x1 - rb, y1));
        bowed(pb, &p, x1 - rb, x0 + rb, y1, bow);
        arc(pb, rb, p(x0, y1 - rb));
        pb.line_to(p(x0, y0 + rt));
        arc(pb, rt, p(x0 + rt, y0));
        pb.close();
    };
    let mut fill = PathBuilder::fill();
    outline(&mut fill, 0.);
    if let Ok(path) = fill.build() {
        window.paint_path(path, gpui::black());
    }
    let mut line = PathBuilder::stroke(px(1.));
    outline(&mut line, 0.5);
    if let Ok(path) = line.build() {
        window.paint_path(path, hsla(0., 0., 1., 0.06));
    }
}

/// A horizontal edge from the current point at `xa` to `xb`, at height `y`,
/// its middle pushed down by `bow`: flat at both ends, deepest in the middle.
fn bowed(
    pb: &mut PathBuilder,
    p: &impl Fn(f32, f32) -> Point<Pixels>,
    xa: f32,
    xb: f32,
    y: f32,
    bow: f32,
) {
    if bow.abs() < 0.05 {
        pb.line_to(p(xb, y));
        return;
    }
    let (xm, q) = ((xa + xb) / 2., (xb - xa) / 4.);
    pb.cubic_bezier_to(p(xm, y + bow), p(xa + q, y), p(xm - q, y + bow));
    pb.cubic_bezier_to(p(xb, y), p(xm + q, y + bow), p(xb - q, y));
}

/// The card's black: a rounded rectangle whose top edge bows up by `bow`,
/// and its hairline at `edge` of the island's.
fn card_shape(b: Ground, c: Rounded, bow: f32, edge: f32, window: &mut Window) {
    let p = |x: f32, y: f32| b.at(WIN_W / 2. + x, y);
    let arc = |pb: &mut PathBuilder, rad: f32, to| {
        pb.arc_to(point(px(rad), px(rad)), px(0.), false, b.sweep(true), to)
    };
    let outline = |pb: &mut PathBuilder, i: f32| {
        let (x0, x1, y0, y1, r) = (
            -c.hw + i,
            c.hw - i,
            c.top + i,
            c.bottom - i,
            (c.r - i).max(0.),
        );
        pb.move_to(p(x0 + r, y0));
        bowed(pb, &p, x0 + r, x1 - r, y0, -bow);
        arc(pb, r, p(x1, y0 + r));
        pb.line_to(p(x1, y1 - r));
        arc(pb, r, p(x1 - r, y1));
        pb.line_to(p(x0 + r, y1));
        arc(pb, r, p(x0, y1 - r));
        pb.line_to(p(x0, y0 + r));
        arc(pb, r, p(x0 + r, y0));
        pb.close();
    };
    let mut fill = PathBuilder::fill();
    outline(&mut fill, 0.);
    if let Ok(path) = fill.build() {
        window.paint_path(path, gpui::black());
    }
    if edge > 0.01 {
        let mut line = PathBuilder::stroke(px(1.));
        outline(&mut line, 0.5);
        if let Ok(path) = line.build() {
            window.paint_path(path, hsla(0., 0., 1., 0.06 * edge));
        }
    }
}

/// The neck between island and card: on each side the arc of a ball of
/// radius `r` wedged between them, joined through both shapes' insides
/// (`inset` deep, past their bowed edges). The same black as both, so no
/// seam shows; it is painted over their hairlines, which end where it starts.
fn neck(b: Ground, island: Rounded, card: Rounded, r: f32, inset: f32, window: &mut Window) {
    // Joined weakly, only the middle holds: the neck narrows to a thread before it snaps.
    let gap = card.top - island.bottom;
    let hold = if gap <= 0. {
        1.
    } else {
        smoothstep(0., 1., 1. - gap / (2. * r))
    };
    let Some([c, i, k]) = wedge(island.narrowed(hold), card.narrowed(hold), r) else {
        return;
    };
    let p = |(x, y): (f32, f32)| b.at(WIN_W / 2. + x, y);
    let mirror = |(x, y): (f32, f32)| (-x, y);
    let inner = |(x, y): (f32, f32)| (x - (c.0 - x) / r * inset, y - (c.1 - y) / r * inset);
    let angle = |(x, y): (f32, f32)| (y - c.1).atan2(x - c.0);
    let large = (angle(i) - angle(k)).rem_euclid(TAU) > PI;
    let arc = |pb: &mut PathBuilder, to| {
        pb.arc_to(point(px(r), px(r)), px(0.), large, b.sweep(false), to)
    };

    let mut fill = PathBuilder::fill();
    fill.move_to(p(mirror(inner(i))));
    fill.line_to(p(inner(i)));
    fill.line_to(p(i));
    arc(&mut fill, p(k));
    fill.line_to(p(inner(k)));
    fill.line_to(p(mirror(inner(k))));
    fill.line_to(p(mirror(k)));
    arc(&mut fill, p(mirror(i)));
    fill.close();
    if let Ok(path) = fill.build() {
        window.paint_path(path, gpui::black());
    }
}

/// A sender's picture in the badge's place. A success, warning or failure
/// still shows as one: a ring in its color and a dot on the corner, so a
/// teammate's win and their bug don't look the same.
fn avatar(alert: &Alert) -> impl IntoElement {
    let kind = alert.kind;
    let tinted = matches!(
        kind,
        AlertKind::Success | AlertKind::Warning | AlertKind::Failure
    );
    // A notice from a service (GitHub) gets a white ring instead: the user
    // knows what it is, and the picture stays whole and centered.
    let branded = !tinted && !alert.brand.is_empty();
    let ringed = tinted || branded;
    let color = if branded { gpui::white() } else { kind.badge() };
    // A black gap between ring and picture, so the ring reads on any photo.
    let pic = gpui::img(std::path::PathBuf::from(alert.image.as_ref()))
        .size_full()
        .rounded_full()
        .when(ringed, |i| i.border_2().border_color(gpui::black()));
    let mark = canvas(
        |_, _, _| {},
        move |b, _, window, _| {
            let c = b.center();
            let p = |x: f32, y: f32| point(c.x + px(x), c.y + px(y));
            let opts = StrokeOptions {
                line_width: 1.8,
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                ..Default::default()
            };
            let mut line = PathBuilder::fill().with_style(PathStyle::Stroke(opts));
            if kind == AlertKind::Success {
                line.move_to(p(-3., 0.3));
                line.line_to(p(-0.9, 2.4));
                line.line_to(p(3.2, -2.4));
            } else {
                line.move_to(p(0., -3.2));
                line.line_to(p(0., 0.6));
                line.move_to(p(0., 3.));
                line.line_to(p(0., 3.1));
            }
            if let Ok(path) = line.build() {
                window.paint_path(path, gpui::black());
            }
        },
    );
    div()
        .flex_none()
        .relative()
        .size(px(AVATAR))
        .rounded_full()
        .when(ringed, |d| d.border_2().border_color(color))
        .child(pic)
        .when(tinted, |d| {
            // Deferred: painted after the ring and the picture, always on top.
            d.child(
                gpui::deferred(
                    div()
                        .absolute()
                        .right(px(-5.))
                        .bottom(px(-5.))
                        .size(px(16.))
                        .rounded_full()
                        .bg(color)
                        .border_2()
                        .border_color(gpui::black())
                        .child(mark.size_full()),
                )
                .with_priority(1),
            )
        })
}

/// What a card's button does.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Press {
    Later,
    /// "View", what the card is for.
    See,
    /// The same, on a card that is for something else.
    Open,
    Confirm(bool),
    Reply(Answer),
}

impl Press {
    /// Whether it is what the card is for, which the eye should land on.
    fn is_action(self) -> bool {
        matches!(
            self,
            Press::See | Press::Confirm(true) | Press::Reply(Answer::Allow)
        )
    }
}

/// The most lines a card gives the text under its title.
fn body_most(a: &Alert) -> usize {
    match a.ask {
        Some(Ask::Choices(_)) => QUESTION_LINES,
        _ => BODY_LINES,
    }
}

/// A card's buttons, left to right. The action stays on the right, where
/// "Approve" has always been: swapping it with "Deny" would turn a habit into
/// the wrong answer. On hover the row sits at the card's right edge, so "View"
/// lands under the thumb too. `whole`: all of what it asks shows.
fn card_buttons(a: &Alert, whole: bool) -> Vec<(SharedString, Press)> {
    let open = || (crate::t!("island-button-open"), Press::Open);
    let later = || (crate::t!("island-button-later"), Press::Later);
    match &a.ask {
        _ if a.kind == AlertKind::Confirm => vec![
            (crate::t!("island-button-deny"), Press::Confirm(false)),
            (crate::t!("island-button-approve"), Press::Confirm(true)),
        ],
        Some(Ask::Permission(_)) => {
            let mut row = vec![
                open(),
                (
                    crate::t!("island-button-reject"),
                    Press::Reply(Answer::Reject),
                ),
            ];
            if whole {
                row.push((
                    crate::t!("island-button-allow"),
                    Press::Reply(Answer::Allow),
                ));
            }
            row
        }
        Some(Ask::Choices(_)) => vec![later(), open()],
        None => vec![later(), (crate::t!("island-button-view"), Press::See)],
    }
}

/// The service's logo file under `icons/`, for a notice's `brand`.
fn brand_icon(brand: &str) -> Option<&'static str> {
    match brand {
        "github" => Some("icons/github.svg"),
        _ => None,
    }
}

/// A notice from a service with no picture of who sent it: the service's
/// logo, white on black like the island, so it reads at a glance.
fn brand_face(brand: &str) -> impl IntoElement {
    div()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .size(px(AVATAR))
        .rounded_full()
        .bg(gpui::white())
        .when_some(brand_icon(brand), |d, path| {
            d.child(
                gpui::svg()
                    .path(path)
                    .size(px(20.))
                    .text_color(gpui::black()),
            )
        })
}

/// A notice's badge: a check for a success, "!" for a warning or a failure, "i" otherwise.
fn badge(kind: AlertKind) -> impl IntoElement {
    let color = kind.badge();
    div()
        .flex_none()
        .size(px(BADGE))
        .rounded_full()
        .bg(color.opacity(0.18))
        .child(
            canvas(
                |_, _, _| {},
                move |b, _, window, _| {
                    let c = b.center();
                    let p = |x: f32, y: f32| point(c.x + px(x), c.y + px(y));
                    let opts = StrokeOptions {
                        line_width: 2.2,
                        line_cap: LineCap::Round,
                        line_join: LineJoin::Round,
                        ..Default::default()
                    };
                    let mut line = PathBuilder::fill().with_style(PathStyle::Stroke(opts));
                    let dot = match kind {
                        AlertKind::Success => {
                            line.move_to(p(-5., 0.5));
                            line.line_to(p(-1.5, 4.));
                            line.line_to(p(5.5, -4.));
                            None
                        }
                        AlertKind::Warning | AlertKind::Failure => {
                            line.move_to(p(0., -5.5));
                            line.line_to(p(0., 1.5));
                            Some(5.)
                        }
                        _ => {
                            line.move_to(p(0., -0.5));
                            line.line_to(p(0., 5.5));
                            Some(-4.5)
                        }
                    };
                    if let Ok(path) = line.build() {
                        window.paint_path(path, color);
                    }
                    if let Some(y) = dot {
                        let r = px(1.4);
                        let mut d = PathBuilder::fill();
                        d.move_to(p(1.4, y));
                        d.arc_to(point(r, r), px(0.), false, true, p(-1.4, y));
                        d.arc_to(point(r, r), px(0.), false, true, p(1.4, y));
                        d.close();
                        if let Ok(path) = d.build() {
                            window.paint_path(path, color);
                        }
                    }
                },
            )
            .size_full(),
        )
}

fn may_approve(armed: Option<(u64, Instant, bool)>, front: Option<u64>, now: Instant) -> bool {
    matches!(armed, Some((n, at, came)) if Some(n) == front && came && now.duration_since(at) >= ARM_AFTER)
}

/// The arming of the card in front: kept while it is the same card, reset for a new one.
fn rearm(
    armed: Option<(u64, Instant, bool)>,
    front: Option<u64>,
    hovered: bool,
    now: Instant,
) -> Option<(u64, Instant, bool)> {
    match front {
        Some(n) if armed.map(|a| a.0) != Some(n) => Some((n, now, !hovered)),
        Some(_) => armed,
        None => None,
    }
}

impl Island {
    /// Frames painted in the last two seconds and the longest gap between them.
    pub fn fps_report(&self) -> String {
        let now = Instant::now();
        let recent: Vec<Instant> = self
            .frames
            .iter()
            .copied()
            .filter(|&t| now - t < Duration::from_secs(2))
            .collect();
        let gap = recent
            .windows(2)
            .map(|w| w[1] - w[0])
            .max()
            .unwrap_or_default();
        format!(
            // l10n: a reply to `arakun` on the command line.
            "{} frames in 2 s, longest gap {} ms",
            recent.len(),
            gap.as_millis()
        )
    }
}

impl Render for Island {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(windows)]
        {
            // Each time: the scale changes with the screen.
            let first = self.window.is_none();
            self.window = win::Handle::of(window);
            if first {
                self.go_home(cx);
            }
        }
        self.arm(Instant::now());
        let now = Instant::now();
        let dt = self
            .last
            .map_or(1. / 120., |l| (now - l).as_secs_f32().min(0.1));
        self.last = Some(now);
        self.frames.push_back(now);
        while self.frames.len() > 400 {
            self.frames.pop_front();
        }
        self.still = cx.reduce_motion();
        let moving = self.step(dt);
        if let Some(c) = &mut self.call {
            let live = c.levels.get(c.phase == Phase::Listening);
            // Up fast, down slow, like a meter.
            let k = if live > c.shown {
                1. - (-dt / 0.04).exp()
            } else {
                1. - (-dt / 0.18).exp()
            };
            c.shown += (live - c.shown) * k;
        }
        if let Some((levels, shown)) = &mut self.recording {
            // Either side talking moves it.
            let live = levels.get(true).max(levels.get(false));
            let k = if live > *shown {
                1. - (-dt / 0.04).exp()
            } else {
                1. - (-dt / 0.18).exp()
            };
            *shown += (live - *shown) * k;
        }
        let t = self.start.elapsed().as_secs_f32();
        // Tucking away overshoots below zero.
        let (w, h) = (self.w.x.max(0.), self.h.x.max(0.));
        let x0 = WIN_W / 2. - w / 2.;
        let hidden = self.view == View::Hidden;
        // Where something `h` high goes that starts `y` from the island's edge.
        let up = self.up;
        let from_top = move |y: f32, h: f32| if up { WIN_H - y - h } else { y };
        // What follows is laid out from the island's top, `oy` under the window's.
        let edge = self.edge;
        let (oy, cut_h) = (edge.top(), edge.cut_h());

        // The card: measured once, removed when back in (and the next one let out).
        if let Some(card) = &mut self.card
            && card.layout.is_none()
        {
            let listed = card.together.len();
            card.layout = Some(CardLayout::measure(&card.alert, listed, window, cx));
        }
        if self
            .card
            .as_ref()
            .and_then(|c| c.gone)
            .is_some_and(|at| at.elapsed().as_secs_f32() >= MELT_FOR)
        {
            self.card = None;
            self.card_hover.reset();
            self.sync_card(cx);
        }
        let card = self.card.as_ref().and_then(|c| {
            let l = c.layout.as_ref()?;
            // Held still, a card is out or in at once: no drip, wobble or melt.
            let since = |at: Instant| {
                if self.still {
                    SETTLED
                } else {
                    at.elapsed().as_secs_f32()
                }
            };
            let lh = c.height(l.h, self.still);
            let g = card_geom(l.w, lh, w, h, since(c.born), c.gone.map(since));
            Some((c, l, g))
        });
        let bounced = self
            .melted
            .filter(|_| !self.still)
            .map_or(0., |at| bounce(at.elapsed().as_secs_f32()));
        let ih = h + bounced;
        let island = Rounded {
            hw: w / 2.,
            top: -100.,
            bottom: ih,
            r: bottom_radius(edge, w, ih),
        };
        let shapes = card.map(|(c, l, g)| {
            let box_ = Rounded {
                hw: g.w / 2.,
                top: g.top,
                bottom: g.top + g.h,
                r: card_radius(c.height(l.h, self.still), g.w, g.h),
            };
            // The hairline shows only once the card hangs free.
            (box_, g, smoothstep(0., CARD_GAP, g.top - ih))
        });
        let card_box = card
            .filter(|(c, ..)| c.gone.is_none())
            .map(|(_, _, g)| Bounds {
                origin: point(px(WIN_W / 2. - g.w / 2.), px(from_top(oy + g.top, g.h))),
                size: size(px(g.w), px(g.h)),
            });

        // The gap over a floating island is its own too: the pointer thrown
        // at the top of the screen lands on it.
        let mut region = vec![[
            x0.floor() as i32,
            from_top(0., oy + ih).floor() as i32,
            w.ceil() as i32 + 1,
            (oy + ih).ceil() as i32 + 1,
        ]];
        if let Some(b) = card_box {
            let (x, y) = (unpx(b.origin.x), unpx(b.origin.y));
            region.push([
                x.floor() as i32,
                y.floor() as i32,
                unpx(b.size.width).ceil() as i32 + 1,
                unpx(b.size.height).ceil() as i32 + 1,
            ]);
        }
        // On its way in it already lets the clicks through.
        if hidden {
            region = vec![[0; 4]];
        }
        if self.region.as_ref() != Some(&region) {
            let rects: Vec<_> = if passthrough() {
                vec![[0; 4]]
            } else {
                region.clone()
            }
            .into_iter()
            .map(|r| Bounds {
                origin: point(px(r[0] as f32), px(r[1] as f32)),
                size: size(px(r[2] as f32), px(r[3] as f32)),
            })
            .collect();
            window.set_input_region(Some(&rects));
            self.region = Some(region);
        }
        // Frames only while the shape moves or something pulses.
        let pulsing = !self.still
            && self
                .feed
                .rows
                .iter()
                .any(|r| matches!(r.status, Status::Working | Status::Waiting));
        let animated = match self.view {
            View::Compact(Phase::Speaking | Phase::Listening) | View::Call => true,
            View::Compact(_) | View::Recording if self.recording.is_some() => true,
            View::Compact(Phase::Working) | View::Busy(..) | View::List(..) => pulsing,
            _ => false,
        };
        let card_moving = self.card.as_ref().is_some_and(|c| {
            c.gone.is_some()
                || c.born.elapsed().as_secs_f32() < 1.5
                || c.grew
                    .is_some_and(|(_, at)| at.elapsed().as_secs_f32() < GROW_FOR)
        }) || self
            .melted
            .is_some_and(|at| at.elapsed().as_secs_f32() < 1.2);
        if moving || card_moving || self.prev_alpha().is_some() {
            window.request_animation_frame();
        } else if animated {
            // Only something pulsing or a waveform, for as long as an agent
            // works or a call runs: on the motion clock, not at the display's rate.
            crate::ui::motion::redraw_on_tick(window);
        } else {
            // At rest: the next change starts its clock fresh instead of jumping by the idle time.
            self.last = None;
        }

        // The line's color comes in as the island closes to it.
        let line = (self.view == View::Line).then(|| {
            let color = self
                .feed
                .rows
                .iter()
                .map(|r| r.status)
                .min_by_key(|s| s.rank())
                .map_or(hsla(0., 0., 1., 0.3), Status::color);
            color.opacity(color.a * smoothstep(20., LINE_H, h))
        });
        let weak = cx.weak_entity();
        let alpha = self.content_alpha();
        let layer = |view: View, a: f32, el: gpui::AnyElement| {
            let (tw, th) = view.size(edge);
            // An open view's rows start under the camera cutout.
            let under = if view.open() { cut_h } else { 0. };
            div()
                .absolute()
                .left(px(WIN_W / 2. - tw / 2.))
                .top(px(
                    from_top(oy + under, th - under) + (1. - a) * if up { 4. } else { -4. }
                ))
                .w(px(tw))
                .h(px(th - under))
                .opacity(a)
                .child(el)
        };
        let mut layers = Vec::new();
        if let Some((v, a)) = self.prev_alpha() {
            layers.push(layer(v, a, self.content(v, t, cx)));
        } else if alpha > 0. {
            layers.push(layer(self.view, alpha, self.content(self.view, t, cx)));
        }
        // The card's text fades in once it let go, rising a little.
        let content = card.filter(|(.., g)| g.alpha > 0.01).map(|(c, l, g)| {
            let lift = (1. - g.alpha) * 4.;
            let top = from_top(oy + g.top, g.h) + if up { 0. } else { lift };
            div()
                .opacity(g.alpha)
                .child(self.card_content(c, l, top, g.h - lift, cx))
        });

        let mh = SMALL_W * 166. / 212.;
        // The raccoon fades before the shape gets narrower than it.
        let face = div()
            .absolute()
            .opacity(smoothstep(SMALL_W, EAR, w) * smoothstep(LINE_H, 24., h))
            .left(px(x0 + FACE_X))
            // Beside the cutout while the island is compact; as it opens, down
            // to the head of what it shows under the cutout.
            .top(px(from_top(oy, h)
                + (h - HEAD_H).clamp(0., cut_h)
                + ((h.min(HEAD_H) - mh) / 2.).max(0.)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    // Windows has no calls: there the raccoon is the island,
                    // to click and to drag.
                    if cfg!(windows) {
                        return;
                    }
                    cx.stop_propagation();
                    this.peek = false;
                    cx.emit(IslandEvent::Face);
                }),
            )
            .child(self.small.clone());

        div()
            .size_full()
            .font_sans()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.menu.is_some() {
                        this.set_menu(None, cx);
                        return;
                    }
                    #[cfg(windows)]
                    this.press(cx);
                    #[cfg(not(windows))]
                    cx.emit(IslandEvent::Pressed);
                }),
            )
            .when(cfg!(windows), |d| {
                d.on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        let open = this.menu.is_none().then_some(Menu::Main);
                        this.set_menu(open, cx);
                    }),
                )
            })
            .child(
                canvas(
                    |_, _, _| {},
                    move |b, _, window, _| {
                        let b = Ground {
                            o: point(b.origin.x, b.origin.y + px(from_top(oy, 0.))),
                            up,
                        };
                        let bow = shapes.map_or(0., |(_, g, _)| 0.6 * g.bulge);
                        if w >= 0.5 && ih >= 0.5 {
                            shape(b, edge, w, ih, bow, window);
                        }
                        if let Some(color) = line {
                            let half = w / 2. - SHOULDER / 4.;
                            let mut fill = PathBuilder::fill();
                            fill.move_to(b.at(WIN_W / 2. - half, 0.));
                            fill.line_to(b.at(WIN_W / 2. + half, 0.));
                            fill.line_to(b.at(WIN_W / 2. + half - 2., ih));
                            fill.line_to(b.at(WIN_W / 2. - half + 2., ih));
                            fill.close();
                            if let Ok(path) = fill.build() {
                                window.paint_path(path, color);
                            }
                        }
                        if let Some((c, g, edge)) = shapes {
                            card_shape(b, c, g.bulge, edge, window);
                            neck(b, island, c, NECK_R * g.join, 1.5 + g.bulge.abs(), window);
                        }
                        // Hover by hand: on leaving, gpui keeps the last pointer
                        // position and a growing shape would claim it again.
                        let inside = Bounds {
                            origin: point(px(x0), px(from_top(0., oy + h))),
                            size: size(px(w), px(oy + h)),
                        };
                        let on_move = weak.clone();
                        window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                            if phase == DispatchPhase::Bubble {
                                let on = inside.contains(&e.position)
                                    || card_box.is_some_and(|c| c.contains(&e.position));
                                let _ = on_move.update(cx, |this, cx| this.hover(on, cx));
                            }
                        });
                        let on_exit = weak.clone();
                        window.on_mouse_event(move |_: &MouseExitEvent, _, _, cx| {
                            let _ = on_exit.update(cx, |this, cx| this.hover(false, cx));
                        });
                    },
                )
                .absolute()
                .size_full(),
            )
            .children(layers)
            .children(content)
            // Its place is the way back's there.
            .when(!self.inner_menu() || self.card.is_some(), |d| d.child(face))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_menu_offers_the_other_ways_to_show_and_ends_with_off() {
        assert!(MenuPick::all(Show::Attention, false).contains(&MenuPick::Show(Show::Always)));
        assert!(!MenuPick::all(Show::Always, false).contains(&MenuPick::Show(Show::Always)));
        assert!(MenuPick::hides(Show::Always).contains(&MenuPick::Show(Show::Attention)));
        assert!(!MenuPick::hides(Show::Attention).contains(&MenuPick::Show(Show::Attention)));
        for show in [Show::Always, Show::Attention] {
            assert!(!MenuPick::all(show, false).contains(&MenuPick::Recenter));
            let picks = MenuPick::all(show, true);
            assert!(picks.contains(&MenuPick::Recenter));
            assert_eq!(picks.last(), Some(&MenuPick::Show(Show::Off)));
            // It has to fit in the island's window.
            let (w, h) = View::Menu(picks.len(), false).size(Edge::Flat);
            assert!(w <= WIN_W && h <= WIN_H);
        }
    }

    #[test]
    fn a_row_offers_only_the_mutes_it_can_have() {
        let mut r = row("a", Status::Working, 1);
        r.project = "shop".into();
        assert_eq!(MenuPick::mutes(&r).len(), 4);
        r.status = Status::Done;
        assert!(!MenuPick::mutes(&r).contains(&MenuPick::Mute(MuteFor::Finish)));
        r.project = SharedString::default();
        assert!(!MenuPick::mutes(&r).contains(&MenuPick::Mute(MuteFor::Project)));
        assert_eq!(
            MenuPick::Mute(MuteFor::Project).label("shop").as_ref(),
            "The whole shop project"
        );
    }

    #[test]
    fn hiding_until_tomorrow_ends_in_the_morning() {
        // A clock whose days start at zero.
        let local = |at: u64| {
            Some(LocalTime {
                year: 2026,
                month: 0,
                day: (at / 86_400) as i32,
                hour: (at / 3600 % 24) as i32,
                minute: 0,
                wday: 0,
            })
        };
        let back = |t: &LocalTime| Some(t.day as u64 * 86_400 + 9 * 3600);
        let hours = |from: u64| (morning(from * 3600, local, back) / 3600) as i64 - from as i64;
        assert_eq!(hours(22), 11, "at night, the next morning");
        assert_eq!(hours(2), 7, "past midnight, the same one");
        assert_eq!(hours(7), 26, "early, tomorrow's");
        assert_eq!(Away::Hour.until(100), 3700);
    }

    #[test]
    fn the_last_rows_corners_follow_the_islands() {
        // Concentric: the island's bottom radius less the inset, for every
        // list size, and the row's own top corners still fit above them.
        for n in 1..=MAX_ROWS {
            let (w, h) = View::List(n, 0).size(Edge::Flat);
            let concentric = bottom_radius(Edge::Flat, w, h) - ROW_INSET;
            assert!(concentric <= ROW_H - ROW_RADIUS, "{n} rows: {concentric}");
        }
    }

    #[test]
    fn the_line_is_out_of_the_way() {
        let (w, h) = View::Line.size(Edge::Flat);
        let (rest, _) = View::Compact(Phase::Idle).size(Edge::Flat);
        assert!(h < 8. && w < 2. * rest);
    }

    fn row(key: &str, status: Status, updated: u64) -> Row {
        Row {
            key: key.to_string().into(),
            status,
            model: "GLM-5.3".into(),
            name: SharedString::default(),
            project: SharedString::default(),
            doing: SharedString::default(),
            elapsed: SharedString::default(),
            cost: SharedString::default(),
            updated,
            stops: false,
        }
    }

    #[test]
    fn a_named_row_shows_its_model_under_the_pointer() {
        let mut r = row("a", Status::Working, 1);
        r.doing = "cargo test".into();
        assert_eq!(r.words(true), ("GLM-5.3".into(), "cargo test".into()));
        r.name = "Fix the login".into();
        assert_eq!(
            r.words(false),
            ("Fix the login".into(), "cargo test".into())
        );
        assert_eq!(r.words(true).1, "GLM-5.3 · cargo test");
        r.doing = SharedString::default();
        assert_eq!(r.words(true).1, "GLM-5.3");
    }

    fn alert(key: &str, kind: AlertKind) -> Alert {
        Alert {
            key: key.to_string().into(),
            kind,
            title: "t".into(),
            subtitle: "s".into(),
            req: SharedString::default(),
            image: SharedString::default(),
            brand: SharedString::default(),
            ask: None,
        }
    }

    #[test]
    fn phase_follows_the_agents() {
        let done = [row("a", Status::Done, 1)];
        assert_eq!(phase_for(&[], false, None), Phase::Sleeping);
        assert_eq!(
            phase_for(&done, false, Some(Duration::from_secs(30))),
            Phase::Idle
        );
        assert_eq!(
            phase_for(&done, false, Some(Duration::from_secs(600))),
            Phase::Sleeping
        );
        let busy = [row("a", Status::Done, 1), row("b", Status::Waiting, 1)];
        assert_eq!(phase_for(&busy, false, None), Phase::Working);
        assert_eq!(phase_for(&busy, true, None), Phase::Alert);
    }

    #[cfg(windows)]
    #[test]
    fn the_list_groups_by_project_when_there_are_several() {
        let of = |key: &str, project: &str| Row {
            project: project.to_string().into(),
            ..row(key, Status::Working, 1)
        };
        let one = [of("a", "shop"), of("b", "shop")];
        assert_eq!(list_view(&one), View::List(2, 0));
        let rows = [
            of("a", "shop"),
            of("b", ""),
            of("c", "arakun"),
            of("d", "shop"),
        ];
        let shown: Vec<_> = listed(&rows)
            .into_iter()
            .map(|(r, head)| (r.key.to_string(), head.map(|h| h.to_string())))
            .collect();
        let head = |s: &str| Some(s.to_string());
        assert_eq!(
            shown,
            [
                ("a".to_string(), head("shop")),
                ("d".to_string(), None),
                ("c".to_string(), head("arakun")),
                ("b".to_string(), head("Other")),
            ]
        );
        assert_eq!(list_view(&rows), View::List(4, 3));
        // The longest list still fits in the island's window.
        let (w, h) = View::List(MAX_ROWS, MAX_ROWS).size(Edge::Flat);
        assert!(w <= WIN_W && h <= WIN_H);
    }

    #[test]
    fn rows_put_what_needs_the_user_first() {
        let mut rows = vec![
            row("done", Status::Done, 9),
            row("old-work", Status::Working, 1),
            row("work", Status::Working, 5),
            row("err", Status::Error, 2),
            row("ask", Status::Waiting, 0),
        ];
        sort_rows(&mut rows);
        let keys: Vec<&str> = rows.iter().map(|r| r.key.as_ref()).collect();
        assert_eq!(keys, ["ask", "err", "work", "old-work", "done"]);
    }

    /// The content plus the island's inner padding must fit the island, so
    /// nothing spills past its edge in a state that shows dots or bars.
    #[test]
    fn dots_and_bars_fit_the_island() {
        // Content is centered up and down; this keeps it off the edges.
        const PAD_Y: f32 = 4.;
        let fits = |view: View, content_w: f32, content_h: f32| {
            let (w, h) = view.size(Edge::Flat);
            assert!(
                CONTENT_X + content_w + PAD_R <= w,
                "{view:?}: {content_w} wide needs {} but the island is {w}",
                CONTENT_X + content_w + PAD_R,
            );
            assert!(
                content_h + 2. * PAD_Y <= h,
                "{view:?}: {content_h} high needs {} but the island is {h}",
                content_h + 2. * PAD_Y,
            );
        };
        for active in 1..=40 {
            let rows: Vec<Row> = (0..active)
                .map(|i| row(&i.to_string(), Status::Working, 0))
                .collect();
            let (shown, more) = dots(&rows);
            let label = if more > 0 {
                format!("+{more}")
            } else {
                String::new()
            };
            let gaps = (shown.len() + usize::from(more > 0) - 1) as f32 * DOT_GAP;
            let w = shown.len() as f32 * DOT + label.len() as f32 * MORE_SIZE * MONO_ADVANCE + gaps;
            fits(busy(&rows), w, DOT.max(MORE_SIZE));
        }
        let w = REC_BARS as f32 * BAR_W + (REC_BARS - 1) as f32 * BAR_GAP;
        fits(View::Recording, w, BARS_H);
    }

    /// One agent becoming seven: the old view's layer would draw six dots
    /// and a "+1" in the room of one, so it doesn't fade out at all.
    #[test]
    fn an_old_view_fades_out_only_while_its_content_still_fits() {
        let working = |n: usize| -> Vec<Row> {
            (0..n)
                .map(|i| row(&i.to_string(), Status::Working, 0))
                .collect()
        };
        let one = busy(&working(1));
        let seven = working(7);
        assert_eq!(one, View::Busy(1, 0));
        assert!(drawn_as(one, &working(1), false));
        assert!(!drawn_as(one, &seven, false));
        assert!(drawn_as(busy(&seven), &seven, false));
        assert!(drawn_as(View::List(3, 0), &working(3), false));
        assert!(!drawn_as(View::List(3, 0), &seven, false));
        // Views whose content doesn't come from the rows always fit.
        assert!(drawn_as(View::Recording, &seven, true));
        assert!(drawn_as(View::Compact(Phase::Idle), &seven, false));
        // Recording starts while the island sleeps: the sleeping view would
        // draw the bars in the raccoon's room, so it doesn't fade out.
        let sleeping = View::Compact(Phase::Sleeping);
        assert!(drawn_as(sleeping, &[], false));
        assert!(!drawn_as(sleeping, &[], true));
        assert!(!drawn_as(one, &working(1), true));
        assert!(drawn_as(View::Compact(Phase::Working), &[], true));
    }

    #[test]
    fn a_card_is_hot_only_after_a_move_once_settled_and_until_it_changes() {
        let at = |x: f32, y: f32| point(px(x), px(y));
        let mut h = CardHover::default();
        // Moves while the card drops don't count, however far.
        assert!(!h.moved(1, at(0., 0.), false));
        assert!(!h.moved(1, at(50., 0.), false));
        // Once settled, a jitter isn't a move, a real one is.
        assert!(!h.moved(1, at(52., 0.), true));
        assert!(h.moved(1, at(60., 0.), true));
        assert!(h.is_hot(1) && !h.is_hot(2));
        // A new card under the same resting pointer starts cold.
        assert!(h.reset());
        assert!(!h.is_hot(1));
        assert!(!h.moved(2, at(60., 0.), true));
        assert!(!h.is_hot(2));
        assert!(h.moved(2, at(70., 0.), true));
        // A position seen on another card is no anchor for this one.
        h.reset();
        assert!(!h.moved(1, at(0., 0.), true));
        assert!(!h.moved(2, at(90., 0.), true));
        assert!(!h.is_hot(2));
        assert!(!h.reset());
    }

    #[test]
    fn dots_cap_at_six() {
        let mut rows: Vec<Row> = (0..8)
            .map(|i| row(&i.to_string(), Status::Working, 0))
            .collect();
        rows.push(row("x", Status::Done, 0));
        let (shown, more) = dots(&rows);
        assert_eq!((shown.len(), more), (6, 2));
        assert_eq!(dots(&rows[..3]).1, 0);
    }

    #[test]
    fn alerts_queue_replace_and_time_out() {
        let t0 = Instant::now();
        let mut q = Alerts::default();
        q.push(alert("a", AlertKind::Finished), t0, false);
        q.push(alert("b", AlertKind::Input), t0, false);
        // A newer alert of a waiting session takes its place in line.
        q.push(alert("b", AlertKind::Error), t0, false);
        assert_eq!(q.queue.len(), 2);
        assert_eq!(q.queue[1].1.kind, AlertKind::Error);
        assert_eq!(q.front().unwrap().1.key.as_ref(), "a");
        // Hovering holds it past its time.
        assert!(!q.tick(t0 + Duration::from_secs(20), true));
        assert!(!q.tick(t0 + Duration::from_secs(25), false));
        assert!(q.tick(t0 + Duration::from_secs(33), false));
        assert_eq!(q.front().unwrap().1.key.as_ref(), "b");
        // The next one gets its own full time.
        assert!(!q.tick(t0 + Duration::from_secs(40), false));
        q.dismiss(t0);
        assert!(q.front().is_none());
        assert!(!q.tick(t0 + Duration::from_secs(99), false));
    }

    #[test]
    fn sessions_that_finish_share_a_card() {
        let t0 = Instant::now();
        let later = |s| t0 + Duration::from_secs(s);
        let mut q = Alerts {
            gather: true,
            ..Alerts::default()
        };
        q.push(alert("a", AlertKind::Finished), t0, false);
        assert!(q.together().is_empty(), "one alone has its own card");
        let (card, _) = q.front().unwrap();
        q.push(alert("b", AlertKind::Finished), later(5), false);
        q.push(alert("", AlertKind::Success), later(6), false);
        let keys = |q: &Alerts| -> Vec<String> {
            q.together()
                .iter()
                .map(|(a, _)| a.key.to_string())
                .collect()
        };
        assert_eq!(keys(&q), ["b", "a"]);
        assert_eq!(q.front().unwrap().0, card, "the same card, with one more");
        // The second one starts its time over, and adds some.
        assert!(!q.tick(later(17), false));
        // One seen in Arakun leaves the card to the other.
        q.retain(later(7), |a| a.key.as_ref() != "a");
        assert_eq!(q.front().unwrap().0, card);
        assert!(q.together().is_empty());
        q.push(alert("c", AlertKind::Finished), later(8), false);
        q.dismiss(later(9));
        assert_eq!(q.front().unwrap().1.kind, AlertKind::Success);
    }

    #[test]
    fn what_needs_the_user_goes_first_and_alone() {
        let t0 = Instant::now();
        let gathering = || Alerts {
            gather: true,
            ..Alerts::default()
        };
        let mut q = gathering();
        q.push(alert("a", AlertKind::Finished), t0, false);
        q.push(alert("b", AlertKind::Finished), t0, false);
        q.push(alert("c", AlertKind::Input), t0, false);
        q.push(alert("d", AlertKind::Error), t0, false);
        assert_eq!(q.front().unwrap().1.key.as_ref(), "c");
        assert!(q.together().is_empty());
        q.dismiss(t0);
        assert_eq!(q.front().unwrap().1.key.as_ref(), "d");
        q.dismiss(t0);
        assert_eq!(q.together().len(), 2);
        // A card under the pointer isn't taken away from it.
        q.push(alert("e", AlertKind::Input), t0, true);
        assert_eq!(q.together().len(), 2);
        q.dismiss(t0);
        assert_eq!(q.front().unwrap().1.key.as_ref(), "e");
        // A session that finished and then asks is no longer one that finished.
        let mut q = gathering();
        q.push(alert("a", AlertKind::Finished), t0, false);
        q.push(alert("a", AlertKind::Input), t0, false);
        assert_eq!(q.queue.len(), 1);
        assert_eq!(q.front().unwrap().1.kind, AlertKind::Input);
    }

    #[test]
    fn the_card_of_several_says_who_and_where() {
        let now = Instant::now();
        let mut rows = [
            row("a", Status::Done, 1),
            row("b", Status::Done, 1),
            row("c", Status::Done, 1),
        ];
        rows[0].name = "Prices".into();
        rows[0].project = "shop".into();
        rows[1].project = "shop".into();
        let (a, b) = (
            alert("a", AlertKind::Finished),
            alert("b", AlertKind::Finished),
        );
        assert!(gathered(&[], &rows).is_none());
        let (card, list) = gathered(&[(&a, now), (&b, now)], &rows).unwrap();
        assert_eq!(card.title.as_ref(), "2 sessions finished");
        assert_eq!(card.subtitle.as_ref(), "In shop");
        assert_eq!(list[0].name.as_ref(), "Prices");
        assert_eq!(list[1].name, rows[1].model, "by its model without a name");
        rows[1].project = "arakun".into();
        let (card, _) = gathered(&[(&a, now), (&b, now)], &rows).unwrap();
        assert_eq!(card.subtitle.as_ref(), "In shop and arakun");
    }

    #[test]
    fn retain_restarts_the_clock_for_a_new_front() {
        let t0 = Instant::now();
        let mut q = Alerts::default();
        q.push(alert("a", AlertKind::Input), t0, false);
        q.push(alert("b", AlertKind::Finished), t0, false);
        q.retain(t0 + Duration::from_secs(10), |a| a.key.as_ref() != "a");
        assert!(!q.tick(t0 + Duration::from_secs(15), false));
        assert!(q.tick(t0 + Duration::from_secs(22), false));
    }

    #[test]
    fn hyprland_tells_the_turned_monitor_apart() {
        let monitors: Vec<serde_json::Value> = serde_json::from_str(
            r#"[{"name":"DP-1","width":1920,"height":1080,"transform":1,"x":0,"y":0},
                {"name":"DP-2","width":1920,"height":1080,"transform":0,"x":1080,"y":420}]"#,
        )
        .unwrap();
        assert_eq!(hyprland_pick(&monitors), Some((1080., 420.)));
    }

    #[test]
    fn the_island_picks_the_landscape_screen() {
        assert_eq!(
            pick_landscape([(0, 1080., 1920.), (1, 1920., 1080.)].into_iter()),
            Some(1)
        );
        assert_eq!(pick_landscape([(0, 1080., 1920.)].into_iter()), None);
        assert_eq!(
            pick_landscape([(0, 1920., 1080.), (1, 2560., 1440.)].into_iter()),
            Some(1)
        );
    }

    #[test]
    fn approving_needs_a_pointer_that_came_and_a_moment() {
        let t0 = Instant::now();
        let late = t0 + Duration::from_secs(2);
        // A card that appears under the pointer: not approvable until it leaves and comes back.
        let a = rearm(None, Some(7), true, t0);
        assert!(!may_approve(a, Some(7), late));
        let a = a.map(|(n, at, _)| (n, at, true));
        assert!(may_approve(a, Some(7), late));
        // Too soon, even with the pointer coming in.
        let b = rearm(None, Some(8), false, t0);
        assert!(!may_approve(b, Some(8), t0 + Duration::from_millis(300)));
        assert!(may_approve(b, Some(8), late));
        // A new card re-arms; the old arming doesn't carry over.
        let c = rearm(b, Some(9), true, late);
        assert!(!may_approve(c, Some(9), late + Duration::from_secs(5)));
        assert_eq!(rearm(c, None, false, late), None);
    }

    #[test]
    fn alerts_next_deadline_sleeps_when_empty_and_tracks_expiry() {
        let t0 = Instant::now();
        let mut alerts = Alerts::default();
        assert_eq!(alerts.next_deadline(t0, false), None);

        alerts.push(
            Alert {
                key: "a".into(),
                kind: AlertKind::Warning,
                title: "Done".into(),
                subtitle: "".into(),
                req: "".into(),
                image: "".into(),
                brand: "".into(),
                ask: None,
            },
            t0,
            false,
        );
        let d = alerts
            .next_deadline(t0 + Duration::from_secs(1), false)
            .unwrap();
        assert!(d > Duration::from_secs(1));
        assert_eq!(
            alerts.next_deadline(t0 + Duration::from_secs(1), true),
            Some(Duration::from_millis(500))
        );

        alerts.dismiss(t0 + Duration::from_secs(2));
        assert_eq!(
            alerts.next_deadline(t0 + Duration::from_secs(2), false),
            None
        );
    }

    #[test]
    fn the_action_is_the_last_button() {
        let last = |a: &Alert, whole| super::card_buttons(a, whole).pop().unwrap();
        let mut a = alert("s1", AlertKind::Confirm);
        assert_eq!(last(&a, true), ("Approve".into(), Press::Confirm(true)));
        a.kind = AlertKind::Input;
        assert_eq!(last(&a, true), ("View".into(), Press::See));
        a.ask = Some(Ask::Permission("npm test".into()));
        assert_eq!(
            last(&a, true),
            ("Allow".into(), Press::Reply(Answer::Allow))
        );
        // What doesn't show whole can't be allowed here.
        let row = super::card_buttons(&a, false);
        assert!(row.iter().all(|(_, p)| *p != Press::Reply(Answer::Allow)));
        assert_eq!(alert_for(&a), None);
    }

    #[test]
    fn a_confirmation_waits_for_its_answer() {
        let t0 = Instant::now();
        let mut q = Alerts::default();
        q.push(alert("h1", AlertKind::Confirm), t0, false);
        q.push(alert("a", AlertKind::Finished), t0, false);
        assert!(!q.tick(t0 + Duration::from_secs(3600), false));
        assert_eq!(q.front().unwrap().1.key.as_ref(), "h1");
        q.retain(t0, |a| a.kind != AlertKind::Confirm);
        assert!(q.tick(t0 + Duration::from_secs(13), false));
    }

    #[test]
    fn long_cards_stay_longer_to_be_read() {
        let mut a = alert("a", AlertKind::Finished);
        assert_eq!(alert_for(&a), Some(ALERT_FOR));
        // 42 words: 30 past the first 12, two more seconds.
        a.subtitle = vec!["palabra"; 41].join(" ").into();
        assert_eq!(alert_for(&a), Some(ALERT_FOR + Duration::from_secs(2)));
        a.subtitle = vec!["palabra"; 400].join(" ").into();
        assert_eq!(alert_for(&a), Some(ALERT_MAX));
        // A notice with nothing to open goes sooner; one with a target stays like a session's.
        assert_eq!(alert_for(&alert("", AlertKind::Success)), Some(NOTICE_FOR));
        assert_eq!(
            alert_for(&alert("open:runs", AlertKind::Failure)),
            Some(ALERT_FOR)
        );
        assert_eq!(alert_for(&alert("h1", AlertKind::Confirm)), None);
    }

    #[test]
    fn notices_get_buttons_only_with_something_to_open() {
        for kind in [
            AlertKind::Finished,
            AlertKind::Input,
            AlertKind::Error,
            AlertKind::Confirm,
        ] {
            assert!(alert("", kind).buttons());
        }
        for kind in [
            AlertKind::Success,
            AlertKind::Warning,
            AlertKind::Failure,
            AlertKind::Info,
        ] {
            assert!(!alert("", kind).buttons());
            assert!(alert("open:runs", kind).buttons());
        }
    }

    #[test]
    fn a_short_notice_times_out_sooner() {
        let t0 = Instant::now();
        let mut q = Alerts::default();
        q.push(alert("", AlertKind::Success), t0, false);
        assert!(!q.tick(t0 + Duration::from_secs(4), false));
        assert!(q.tick(t0 + Duration::from_secs(5), false));
    }

    #[test]
    fn the_card_drips_out_joined_and_hangs_free() {
        let (w, h, iw, ih) = (440., 150., 240., 32.);
        // Starts hidden inside the island, not yet joined.
        let g = card_geom(w, h, iw, ih, 0., None);
        assert!(g.top + g.h <= ih && g.join == 0.);
        // Joined while it drops, let go when it snaps, settled CARD_GAP under it.
        assert!(card_geom(w, h, iw, ih, snap_at() - 0.01, None).join > 0.9);
        let g = card_geom(w, h, iw, ih, snap_at() + 0.1, None);
        assert_eq!(g.join, 0.);
        let g = card_geom(w, h, iw, ih, 3., None);
        assert!((g.top - ih - CARD_GAP).abs() < 0.1 && (g.h - h).abs() < 0.1 && g.alpha == 1.);
    }

    #[test]
    fn a_still_card_is_drawn_settled_out_or_in() {
        let (w, h, iw, ih) = (440., 150., 240., 32.);
        let g = card_geom(w, h, iw, ih, SETTLED, None);
        assert!((g.top - ih - CARD_GAP).abs() < 0.01 && (g.h - h).abs() < 0.01);
        assert!(g.alpha == 1. && g.join == 0. && g.bulge.abs() < 0.01);
        let g = card_geom(w, h, iw, ih, SETTLED, Some(SETTLED));
        assert!(g.join == 0. && g.alpha == 0. && g.top + g.h < ih);
    }

    #[test]
    fn nothing_hangs_under_the_island_once_the_card_is_in() {
        let (w, h, iw, ih) = (440., 175., 170., 30.);
        let g = card_geom(w, h, iw, ih, 5., Some(MELT_FOR));
        assert_eq!(g.join, 0.);
        assert!(g.top + g.h < ih, "the card is inside: {g:?}");
        assert!(g.w < iw);
        // The neck lets go while the card goes in: none at the end.
        let island = Rounded {
            hw: iw / 2.,
            top: -100.,
            bottom: ih,
            r: bottom_radius(Edge::Flat, iw, ih),
        };
        let card = Rounded {
            hw: g.w / 2.,
            top: g.top,
            bottom: g.top + g.h,
            r: card_radius(h, g.w, g.h),
        };
        assert!(wedge(island, card, NECK_R).is_none());
    }

    #[test]
    fn the_neck_joins_only_what_is_close() {
        let island = Rounded {
            hw: 120.,
            top: -100.,
            bottom: 32.,
            r: 12.,
        };
        let card = |top: f32| Rounded {
            hw: 220.,
            top,
            bottom: top + 150.,
            r: 26.,
        };
        // Wider apart than the ball: nothing joins them.
        assert!(wedge(island, card(32. + 2. * NECK_R + 1.), NECK_R).is_none());
        // Close: the ball sits beside the island, touching both.
        let [c, i, k] = wedge(island, card(38.), NECK_R).unwrap();
        assert!(c.0 > 100.);
        let dist = |a: (f32, f32)| (a.0 - c.0).hypot(a.1 - c.1);
        assert!((dist(i) - NECK_R).abs() < 0.1 && (dist(k) - NECK_R).abs() < 0.1);
        // A small card poking out of the bottom gets fillets on its sides.
        let drop = Rounded {
            hw: 60.,
            top: 20.,
            bottom: 60.,
            r: 20.,
        };
        let [c, _, k] = wedge(island, drop, 8.).unwrap();
        assert!((c.0 - 68.).abs() < 0.5 && (k.0 - 60.).abs() < 0.5);
    }

    #[test]
    fn amber_and_red_need_the_user() {
        assert!(!needs_you(&[]));
        assert!(!needs_you(&[
            row("a", Status::Working, 1),
            row("b", Status::Done, 1)
        ]));
        assert!(needs_you(&[
            row("a", Status::Working, 1),
            row("b", Status::Waiting, 1)
        ]));
        assert!(needs_you(&[row("a", Status::Error, 1)]));
    }

    #[test]
    fn always_and_off_ignore_what_calls() {
        let now = Instant::now();
        let mut p = Presence::default();
        assert!(p.out(Show::Always, false, now));
        assert!(p.out(Show::Always, true, now));
        assert!(!p.out(Show::Off, true, now));
        assert!(!p.out(Show::Off, false, now));
    }

    #[test]
    fn a_hiding_island_comes_out_while_called_and_a_moment_after() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut p = Presence::default();
        // Nothing called it yet: tucked away, nothing to wait for.
        assert!(!p.out(Show::Attention, false, t0));
        assert_eq!(p.wait(t0), None);
        assert!(p.out(Show::Attention, true, at(100)));
        assert_eq!(p.wait(at(100)), None);
        // The call ends: still out for the grace, then gone.
        assert!(p.out(Show::Attention, false, at(1_000)));
        assert_eq!(
            p.wait(at(1_500)),
            Some(HIDE_AFTER - Duration::from_millis(500))
        );
        assert!(p.out(Show::Attention, false, at(2_900)));
        assert!(!p.out(Show::Attention, false, at(3_000)));
        assert_eq!(p.wait(at(3_000)), None);
    }

    #[test]
    fn a_call_in_the_grace_starts_it_over() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut p = Presence::default();
        p.out(Show::Attention, true, t0);
        p.out(Show::Attention, false, at(1_000));
        assert!(p.out(Show::Attention, true, at(2_500)));
        assert!(p.out(Show::Attention, false, at(4_000)));
        assert!(p.out(Show::Attention, false, at(5_900)));
        assert!(!p.out(Show::Attention, false, at(6_000)));
    }

    #[test]
    fn a_new_island_starts_as_the_app_said() {
        assert_eq!(starting_show(None), Show::Always);
        assert_eq!(starting_show(Some("attention")), Show::Attention);
        assert_eq!(starting_show(Some("later")), Show::Always);
        // Hiding from the start: no blink before the first feed.
        let mut p = Presence::default();
        assert!(!p.out(starting_show(Some("attention")), false, Instant::now()));
    }

    #[test]
    fn the_island_choice_has_a_stable_name() {
        for show in Show::ALL {
            assert_eq!(Show::from_id(show.id()), Some(show));
        }
        assert_eq!(Show::from_id("attention"), Some(Show::Attention));
        assert_eq!(Show::from_id("sometimes"), None);
    }

    #[test]
    fn a_hidden_island_takes_no_room() {
        for edge in [Edge::Flat, Edge::Notch { w: 200., h: 32. }] {
            assert_eq!(View::Hidden.size(edge), (0., 0.));
        }
    }

    #[test]
    fn elapsed_reads_like_a_clock() {
        assert_eq!(fmt_elapsed(Duration::from_secs(58)), "0:58");
        assert_eq!(fmt_elapsed(Duration::from_secs(761)), "12:41");
        assert_eq!(fmt_elapsed(Duration::from_secs(3727)), "1:02:07");
    }
}
