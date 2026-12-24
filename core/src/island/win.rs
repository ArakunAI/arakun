//! What the island asks Windows itself: GPUI there says nothing of a pointer
//! that left the window.

use gpui::Window;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::Foundation::{HWND, POINT};
use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
use windows_sys::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, GetCursorPos};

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
