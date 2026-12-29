//! Keeps the transparent controls window glued on top of the video window.

use crate::store::Place;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    ClientToScreen, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTONULL, MONITORINFO, MonitorFromRect, MonitorFromWindow,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GWLP_HWNDPARENT, GetClientRect, GetForegroundWindow, GetWindowLongW, GetWindowRect, HWND_NOTOPMOST, HWND_TOPMOST, ICON_BIG, IMAGE_ICON, IsIconic, IsWindowVisible, IsZoomed, LR_DEFAULTSIZE, LoadImageW,
    SW_RESTORE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SendMessageW, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    WM_NCDESTROY, WM_SETICON, WM_WINDOWPOSCHANGED, WS_EX_TOPMOST,
};

pub struct Link {
    video: HWND,
    controls: HWND,
    last: (i32, i32, i32, i32),
    /// Where the controls really were after that.
    placed: (i32, i32, i32, i32),
    /// In front of everything because it fills the screen, and not because the user asked for it.
    raised: bool,
}

fn hwnd(window: &slint::Window) -> Option<HWND> {
    match window.window_handle().window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get() as HWND),
        _ => None,
    }
}

/// Gives the taskbar the icon of the program file (number 1 in kplayer.rc). Slint sets
/// only the small one of the title bar when it creates a window.
fn set_taskbar_icon(window: HWND) {
    unsafe {
        let icon = LoadImageW(GetModuleHandleW(std::ptr::null()), 1 as _, IMAGE_ICON, 0, 0, LR_DEFAULTSIZE);
        if !icon.is_null() {
            SendMessageW(window, WM_SETICON, ICON_BIG as usize, icon as isize);
        }
    }
}

/// Left, top, right and bottom on the screen.
fn edges(window: HWND) -> (i32, i32, i32, i32) {
    let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    unsafe { GetWindowRect(window, &mut r) };
    (r.left, r.top, r.right, r.bottom)
}

/// Left, top, width and height the controls must have; `None` while the video window is minimised.
fn wanted(video: HWND) -> Option<(i32, i32, i32, i32)> {
    let mut rect = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    let mut origin = POINT { x: 0, y: 0 };
    unsafe {
        if IsIconic(video) != 0 || GetClientRect(video, &mut rect) == 0 || ClientToScreen(video, &mut origin) == 0 {
            return None;
        }
    }
    // One pixel short: an OpenGL window covering the whole monitor exactly can bypass
    // desktop composition, which freezes the transparent overlay.
    let (width, height) = (rect.right, rect.bottom - 1);
    (width > 0 && height > 0).then_some((origin.x, origin.y, width, height))
}

fn place(controls: HWND, (x, y, width, height): (i32, i32, i32, i32)) {
    unsafe { SetWindowPos(controls, std::ptr::null_mut(), x, y, width, height, SWP_NOZORDER | SWP_NOACTIVATE) };
}

/// Whether the window covers its screen exactly; one that is only maximised does not.
fn fills_screen(window: HWND) -> bool {
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    // SAFETY: the structure carries its own size.
    if unsafe { GetMonitorInfoW(MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST), &mut info) } == 0 {
        return false;
    }
    let screen = info.rcMonitor;
    edges(window) == (screen.left, screen.top, screen.right, screen.bottom)
}

fn is_topmost(window: HWND) -> bool {
    unsafe { GetWindowLongW(window, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST != 0 }
}

/// Moves the controls together with the video window. While the mouse holds the title bar or an edge,
/// Windows runs a loop of its own and the timer that calls `sync` stands still.
unsafe extern "system" fn follow(video: HWND, msg: u32, w: WPARAM, l: LPARAM, id: usize, controls: usize) -> LRESULT {
    // SAFETY: called by Windows with the arguments of the message, which go on unchanged.
    let result = unsafe { DefSubclassProc(video, msg, w, l) };
    match msg {
        WM_WINDOWPOSCHANGED => {
            if let Some(now) = wanted(video) {
                place(controls as HWND, now);
            }
        }
        WM_NCDESTROY => unsafe {
            RemoveWindowSubclass(video, Some(follow), id);
        },
        _ => {}
    }
    result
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
        // SAFETY: both windows belong to this thread.
        unsafe { SetWindowSubclass(video, Some(follow), 1, controls as usize) };
        set_taskbar_icon(video);
        Some(Self { video, controls, last: (0, 0, 0, 0), placed: (0, 0, 0, 0), raised: false })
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

    /// Windows takes its own taskbar away from a full screen, but docks and bars of other programs stay in
    /// front of all usual windows. So the window goes in front too, while it fills the screen and is in use.
    /// `always`: the user wants it in front anyway.
    pub fn keep_in_front(&mut self, always: bool) {
        let front = unsafe { GetForegroundWindow() };
        // Between two windows there is none for a moment.
        if front.is_null() {
            return;
        }
        let used = front == self.video || front == self.controls;
        let wanted = always || used && !self.is_minimized() && fills_screen(self.video);
        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
        if wanted && !is_topmost(self.video) {
            self.raised = true;
            // The controls belong to that window and go with it.
            unsafe { SetWindowPos(self.video, HWND_TOPMOST, 0, 0, 0, 0, flags) };
        } else if !wanted && self.raised {
            self.raised = false;
            unsafe {
                SetWindowPos(self.video, HWND_NOTOPMOST, 0, 0, 0, 0, flags);
                // That leaves it in front of the usual windows, also of the one that the user has just opened.
                if !used && !is_topmost(front) {
                    SetWindowPos(self.controls, front, 0, 0, 0, 0, flags);
                    SetWindowPos(self.video, self.controls, 0, 0, 0, 0, flags);
                }
            }
        }
    }

    /// Matches the controls to the video's client area; does nothing if neither has moved. Slint gives
    /// the controls a size of its own when they are shown, which can come after the first call.
    pub fn sync(&mut self) {
        let Some(now) = wanted(self.video) else { return };
        if now != self.last || edges(self.controls) != self.placed {
            self.last = now;
            place(self.controls, now);
            self.placed = edges(self.controls);
        }
    }
}
