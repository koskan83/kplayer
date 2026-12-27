//! The title bar of the window, dark like the rest of the program.

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};

/// Does nothing before the native window exists, or on a Windows that does not know this.
pub fn darken(window: &slint::Window) {
    let handle = window.window_handle();
    let Some(RawWindowHandle::Win32(native)) = handle.window_handle().ok().map(|h| h.as_raw()) else { return };
    let on = 1i32;
    // SAFETY: the value is a BOOL that lives through the call.
    unsafe { DwmSetWindowAttribute(native.hwnd.get() as _, DWMWA_USE_IMMERSIVE_DARK_MODE as _, (&raw const on).cast(), 4) };
}
