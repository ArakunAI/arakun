//! What the island asks Windows itself: where the pointer is, since GPUI says
//! nothing there of one that left the window, and where its window goes, since
//! GPUI can't move one. Everything here is in the screen's pixels but `pointer`.

use gpui::Window;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows_sys::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITOR_DEFAULTTONEAREST,
    MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MONITORINFOEXW, MonitorFromPoint, MonitorFromWindow,
    ScreenToClient,
};
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, EnumWindows, GWL_EXSTYLE, GWL_STYLE, GetClassNameW, GetCursorPos,
    GetSystemMetrics, GetWindowLongW, GetWindowRect, IsIconic, IsWindowVisible, IsZoomed,
    SM_SWAPBUTTON, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SetWindowPos, USER_DEFAULT_SCREEN_DPI,
    WS_CAPTION, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
    WS_THICKFRAME,
};

use crate::settings::IslandPlace;

/// The island's window. It lives as long as the process, which ends with it.
#[derive(Clone, Copy)]
pub struct Handle {
    hwnd: isize,
    scale: f32,
}

impl Handle {
    pub fn of(window: &Window) -> Option<Handle> {
        match HasWindowHandle::window_handle(window).ok()?.as_raw() {
            RawWindowHandle::Win32(h) => Some(Handle {
                hwnd: h.hwnd.get(),
                scale: window.scale_factor(),
            }),
            _ => None,
        }
    }
}

/// Where the pointer is, from the window's top left corner, in its points.
pub fn pointer(window: Handle) -> Option<(f32, f32)> {
    let mut at = POINT { x: 0, y: 0 };
    // SAFETY: `at` outlives both calls, and the window is this process's own.
    let ok =
        unsafe { GetCursorPos(&mut at) != 0 && ScreenToClient(window.hwnd as HWND, &mut at) != 0 };
    ok.then(|| (at.x as f32 / window.scale, at.y as f32 / window.scale))
}

/// Lets the process `pid` bring its window to the front.
pub fn allow_front(pid: u32) {
    // SAFETY: takes a process id by value; a wrong one only fails.
    unsafe {
        AllowSetForegroundWindow(pid);
    }
}

/// Where the pointer is on the screens.
pub fn cursor() -> Option<(i32, i32)> {
    let mut at = POINT { x: 0, y: 0 };
    // SAFETY: `at` outlives the call.
    (unsafe { GetCursorPos(&mut at) } != 0).then_some((at.x, at.y))
}

/// Whether the button that clicks is down, with the buttons swapped or not.
pub fn pressed() -> bool {
    // SAFETY: both only read the state of the input devices.
    unsafe {
        let key = if GetSystemMetrics(SM_SWAPBUTTON) != 0 {
            VK_RBUTTON
        } else {
            VK_LBUTTON
        };
        GetAsyncKeyState(key.into()) < 0
    }
}

/// Where a window is and its size.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Frame {
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
}

/// The window's size for one of `width` by `height` points, on the screen it is on.
pub fn sized(window: Handle, width: f32, height: f32) -> (i32, i32) {
    // SAFETY: the window is this process's own; 0 only for one that is gone.
    let dpi = unsafe { GetDpiForWindow(window.hwnd as HWND) };
    let scale = if dpi == 0 {
        window.scale
    } else {
        dpi as f32 / USER_DEFAULT_SCREEN_DPI as f32
    };
    (
        (width * scale).round() as i32,
        (height * scale).round() as i32,
    )
}

pub fn frame(window: Handle) -> Option<Frame> {
    let mut r = RECT::default();
    // SAFETY: `r` outlives the call, and the window is this process's own.
    (unsafe { GetWindowRect(window.hwnd as HWND, &mut r) } != 0).then_some(Frame {
        left: r.left,
        top: r.top,
        width: r.right - r.left,
        height: r.bottom - r.top,
    })
}

/// Moves the window and gives it a size. GPUI hears of it at once, so never
/// call it while the app is being updated or drawn.
pub fn put(window: Handle, to: Frame) {
    // SAFETY: the window is this process's own, and this is its thread.
    unsafe {
        SetWindowPos(
            window.hwnd as HWND,
            std::ptr::null_mut(),
            to.left,
            to.top,
            to.width,
            to.height,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

/// Moves the window, with `put`'s caution.
pub fn move_to(window: Handle, x: i32, y: i32) {
    // SAFETY: the window is this process's own, and this is its thread.
    unsafe {
        SetWindowPos(
            window.hwnd as HWND,
            std::ptr::null_mut(),
            x,
            y,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

/// A screen: its name, whether it is the main one, and the part of it the
/// taskbar leaves free.
#[derive(Clone, PartialEq, Debug)]
pub struct Screen {
    pub name: String,
    pub main: bool,
    pub work: Work,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Work {
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
}

/// `MONITORINFOF_PRIMARY`, which windows-sys keeps in another feature.
const PRIMARY: u32 = 1;

fn screen(monitor: HMONITOR) -> Option<Screen> {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    // SAFETY: a MONITORINFOEXW starts with its MONITORINFO, and its size says which it is.
    let ok = unsafe { GetMonitorInfoW(monitor, (&raw mut info).cast::<MONITORINFO>()) } != 0;
    let work = info.monitorInfo.rcWork;
    ok.then(|| Screen {
        name: String::from_utf16_lossy(&info.szDevice)
            .trim_end_matches('\0')
            .to_string(),
        main: info.monitorInfo.dwFlags & PRIMARY != 0,
        work: Work {
            left: work.left,
            top: work.top,
            width: work.right - work.left,
            height: work.bottom - work.top,
        },
    })
}

/// The screen at a point, or the closest one.
fn screen_at(x: i32, y: i32) -> Option<Screen> {
    // SAFETY: takes a point by value.
    screen(unsafe { MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST) })
}

/// The screen called `name`, or the main one.
fn screen_named(name: &str) -> Option<Screen> {
    unsafe extern "system" fn each(
        monitor: HMONITOR,
        _: HDC,
        _: *mut RECT,
        all: LPARAM,
    ) -> windows_sys::core::BOOL {
        // SAFETY: `all` is the vector below, alive for the whole call.
        unsafe { &mut *(all as *mut Vec<HMONITOR>) }.push(monitor);
        1
    }
    let mut all: Vec<HMONITOR> = Vec::new();
    if !name.is_empty() {
        // SAFETY: `each` runs during the call only, with `all`.
        unsafe {
            EnumDisplayMonitors(
                std::ptr::null_mut(),
                std::ptr::null(),
                Some(each),
                &raw mut all as LPARAM,
            );
        }
    }
    all.into_iter()
        .filter_map(screen)
        .find(|s| s.name == name)
        .or_else(|| {
            // SAFETY: takes a point by value.
            screen(unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) })
        })
}

/// Where a window of this size goes for `place`: its left and top.
pub fn home(place: Option<&IslandPlace>, (width, height): (i32, i32)) -> Option<(i32, i32)> {
    let s = screen_named(place.map_or("", |p| &p.screen))?;
    let across = place.map_or(MIDDLE, |p| p.across);
    let top = if place.is_some_and(|p| p.bottom) {
        s.work.top + s.work.height - height
    } else {
        s.work.top
    };
    Some((left_for(s.work, across, width), top))
}

/// What to keep for an island let go with the pointer at (x, y). `None` for
/// where it is without being moved.
pub fn dropped(x: i32, y: i32, width: i32) -> Option<IslandPlace> {
    let s = screen_at(x, y)?;
    let across = across_for(s.work, x, width);
    let bottom = y - s.work.top > s.work.height / 2;
    (!s.main || across != MIDDLE || bottom).then_some(IslandPlace {
        screen: s.name,
        across,
        bottom,
    })
}

/// A window that may cover the island's screen.
#[derive(Clone, Copy)]
struct Over {
    rect: RECT,
    /// Above the others whether it is in use or not, as a floating video is.
    topmost: bool,
    /// Maximized with a frame: it leaves the screen's edges to Windows.
    maximized: bool,
}

/// What the window in front takes of a screen.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Front {
    /// All of it, as a game or a video does.
    FullScreen,
    /// All but the taskbar.
    Maximized,
    Less,
}

/// What the window in front takes of the screen the island is on.
pub fn front(window: Handle) -> Front {
    unsafe extern "system" fn each(hwnd: HWND, all: LPARAM) -> windows_sys::core::BOOL {
        // SAFETY: `all` is the vector below, alive for the whole call.
        unsafe { &mut *(all as *mut Vec<HWND>) }.push(hwnd);
        1
    }
    let mut all: Vec<HWND> = Vec::new();
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `info` and `all` outlive the calls, and `each` runs only during its own.
    let ok = unsafe {
        let monitor = MonitorFromWindow(window.hwnd as HWND, MONITOR_DEFAULTTONEAREST);
        GetMonitorInfoW(monitor, &mut info) != 0
            && EnumWindows(Some(each), &raw mut all as LPARAM) != 0
    };
    // Windows lists them from the front to the back.
    if !ok {
        return Front::Less;
    }
    covers(info.rcMonitor, all.into_iter().filter_map(over))
}

/// The window as one an app shows its content in; `None` for the desktop, a
/// hidden window, and helpers such as tooltips and overlays.
fn over(hwnd: HWND) -> Option<Over> {
    const HELPER: u32 = WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE;
    let mut rect = RECT::default();
    let mut cloaked = 0u32;
    let mut class = [0u16; 32];
    // SAFETY: every buffer outlives its call and is passed with its size; a
    // window gone since only makes the calls fail.
    unsafe {
        if IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 {
            return None;
        }
        let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        if ex & HELPER != 0 || GetWindowRect(hwnd, &mut rect) == 0 {
            return None;
        }
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED as u32,
            (&raw mut cloaked).cast(),
            size_of::<u32>() as u32,
        );
        let n = GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32);
        let class = String::from_utf16_lossy(&class[..n.max(0) as usize]);
        if cloaked != 0 || matches!(class.as_str(), "Progman" | "WorkerW") {
            return None;
        }
        let framed = GetWindowLongW(hwnd, GWL_STYLE) as u32 & (WS_CAPTION | WS_THICKFRAME) != 0;
        Some(Over {
            rect,
            topmost: ex & WS_EX_TOPMOST != 0,
            maximized: framed && IsZoomed(hwnd) != 0,
        })
    }
}

/// What the front window on `screen` takes of it. One that only floats above
/// the others doesn't count as the front.
fn covers(screen: RECT, front_to_back: impl IntoIterator<Item = Over>) -> Front {
    for w in front_to_back {
        let r = w.rect;
        let on_it = r.left < screen.right
            && r.right > screen.left
            && r.top < screen.bottom
            && r.bottom > screen.top;
        if !on_it {
            continue;
        }
        let whole = r.left <= screen.left
            && r.top <= screen.top
            && r.right >= screen.right
            && r.bottom >= screen.bottom;
        if whole && !w.maximized {
            return Front::FullScreen;
        }
        if !w.topmost {
            return if w.maximized {
                Front::Maximized
            } else {
                Front::Less
            };
        }
    }
    Front::Less
}

/// `IslandPlace::across` of the middle, and of the whole width.
const MIDDLE: u32 = 5_000;
const WHOLE: i64 = 10_000;
/// Let go this close to the middle, in shares of the window's width, it goes there.
const SNAP: f32 = 0.08;
/// How much of the window's width an open list takes on each side of the
/// middle, with a margin: that much stays on the screen.
const HALF_OPEN: f32 = 250. / 560.;

/// The window's left for its middle at `across`, with an open list on the screen.
fn left_for(work: Work, across: u32, width: i32) -> i32 {
    let half = (width as f32 * HALF_OPEN) as i32;
    let middle = work.left + (i64::from(work.width) * i64::from(across) / WHOLE) as i32;
    let (least, most) = (work.left + half, work.left + work.width - half);
    let middle = if least <= most {
        middle.clamp(least, most)
    } else {
        work.left + work.width / 2
    };
    middle - width / 2
}

fn across_for(work: Work, x: i32, width: i32) -> u32 {
    let middle = work.left + work.width / 2;
    if ((x - middle).abs() as f32) < width as f32 * SNAP {
        return MIDDLE;
    }
    let from_left = i64::from((x - work.left).clamp(0, work.width));
    (from_left * WHOLE / i64::from(work.width.max(1))) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORK: Work = Work {
        left: 2560,
        top: -434,
        width: 1440,
        height: 2512,
    };

    #[test]
    fn an_island_not_moved_is_in_the_middle() {
        assert_eq!(left_for(WORK, MIDDLE, 560), 2560 + 720 - 280);
    }

    #[test]
    fn it_goes_back_to_where_it_was_let_go() {
        let x = 2560 + 400;
        let left = left_for(WORK, across_for(WORK, x, 560), 560);
        assert!((left + 280 - x).abs() <= 1, "{left}");
    }

    fn over(left: i32, top: i32, right: i32, bottom: i32) -> Over {
        Over {
            rect: RECT {
                left,
                top,
                right,
                bottom,
            },
            topmost: false,
            maximized: false,
        }
    }

    #[test]
    fn only_a_full_screen_app_in_front_covers_the_screen() {
        let screen = over(0, 0, 1920, 1080).rect;
        let full = over(0, 0, 1920, 1080);
        let window = over(100, 100, 900, 700);
        assert_eq!(covers(screen, [full, window]), Front::FullScreen);
        // Another window in front of it, on this screen or on the next one.
        assert_eq!(covers(screen, [window, full]), Front::Less);
        assert_eq!(
            covers(screen, [over(1920, 0, 3840, 1080), full]),
            Front::FullScreen
        );
        // A floating video over a game.
        let floating = Over {
            topmost: true,
            ..window
        };
        assert_eq!(covers(screen, [floating, full]), Front::FullScreen);
        // A maximized window, where the taskbar hides itself.
        let maximized = Over {
            maximized: true,
            ..over(-8, -8, 1928, 1088)
        };
        assert_eq!(covers(screen, [maximized, full]), Front::Maximized);
        assert_eq!(covers(screen, [floating, maximized]), Front::Maximized);
        assert_eq!(covers(screen, [window, maximized]), Front::Less);
        assert_eq!(covers(screen, []), Front::Less);
    }

    #[test]
    fn near_the_middle_it_snaps() {
        assert_eq!(across_for(WORK, 2560 + 720 + 40, 560), MIDDLE);
        assert_ne!(across_for(WORK, 2560 + 720 + 60, 560), MIDDLE);
    }

    #[test]
    fn an_open_list_stays_on_the_screen() {
        // The list is 480 wide in a window 560 wide.
        for (x, scale) in [(0, 1), (9_999, 1), (0, 2), (10_000, 2)] {
            let width = 560 * scale;
            let middle = left_for(WORK, x, width) + width / 2;
            assert!(middle - 240 * scale >= WORK.left);
            assert!(middle + 240 * scale <= WORK.left + WORK.width);
        }
        // A screen too narrow for it gets it in the middle.
        let narrow = Work { width: 300, ..WORK };
        assert_eq!(left_for(narrow, 0, 560) + 280, 2560 + 150);
    }
}
