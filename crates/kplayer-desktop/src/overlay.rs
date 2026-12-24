//! Keeps the transparent controls window glued on top of the video window.

use crate::store::Place;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::{ClientToScreen, MONITOR_DEFAULTTONULL, MonitorFromRect};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GWLP_HWNDPARENT, GetClientRect, IsIconic, IsWindowVisible, IsZoomed, SW_RESTORE, SWP_NOACTIVATE, SWP_NOZORDER,
    SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, ShowWindow,
};

pub struct Link {
    video: HWND,
    controls: HWND,
    last: (i32, i32, i32, i32),
}

fn hwnd(window: &slint::Window) -> Option<HWND> {
    match window.window_handle().window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get() as HWND),
        _ => None,
    }
}

/// Whether the window exists natively and is on screen.
pub fn is_ready(window: &slint::Window) -> bool {
    hwnd(window).is_some_and(|h| unsafe { IsWindowVisible(h) } != 0)
}

/// Whether the title bar of a window there could be reached; a screen may be gone.
pub fn is_on_screen(place: &Place) -> bool {
    let rect = RECT { left: place.x, top: place.y, right: place.x + place.width as i32, bottom: place.y + 30 };
    !unsafe { MonitorFromRect(&rect, MONITOR_DEFAULTTONULL) }.is_null()
}

impl Link {
    /// `None` until both native windows exist.
    pub fn new(video: &slint::Window, controls: &slint::Window) -> Option<Self> {
        let (video, controls) = (hwnd(video)?, hwnd(controls)?);
        // An owned window always stays above its owner, hides when the owner is
        // minimised, and has no taskbar button of its own.
        unsafe { SetWindowLongPtrW(controls, GWLP_HWNDPARENT, video as isize) };
        Some(Self { video, controls, last: (0, 0, 0, 0) })
    }

    pub fn video_handle(&self) -> isize {
        self.video as isize
    }

    pub fn is_minimized(&self) -> bool {
        unsafe { IsIconic(self.video) != 0 }
    }

    pub fn is_maximized(&self) -> bool {
        unsafe { IsZoomed(self.video) != 0 }
    }

    /// Brings the window in front of the others.
    pub fn raise(&self) {
        unsafe {
            if IsIconic(self.video) != 0 {
                ShowWindow(self.video, SW_RESTORE);
            }
            // The keyboard belongs to the controls.
            SetForegroundWindow(self.controls);
        }
    }

    /// Matches the controls to the video's client area; does nothing if it has not moved.
    pub fn sync(&mut self) {
        let mut rect = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        let mut origin = POINT { x: 0, y: 0 };
        unsafe {
            if IsIconic(self.video) != 0
                || GetClientRect(self.video, &mut rect) == 0
                || ClientToScreen(self.video, &mut origin) == 0
            {
                return;
            }
        }
        // One pixel short: an OpenGL window covering the whole monitor exactly can bypass
        // desktop composition, which freezes the transparent overlay.
        let now = (origin.x, origin.y, rect.right, rect.bottom - 1);
        if now != self.last && now.2 > 0 && now.3 > 0 {
            self.last = now;
            unsafe {
                SetWindowPos(
                    self.controls,
                    std::ptr::null_mut(),
                    now.0,
                    now.1,
                    now.2,
                    now.3,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
        }
    }
}
