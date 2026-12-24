//! The real YouTube site inside our window, shown by the WebView2 that comes with Windows.
//! Signing in happens on Google's own page; the cookies stay with this browser.

use crate::app::Msg;
use crate::store;
use slint::PhysicalSize;
use std::sync::mpsc::Sender;
use wry::dpi::{PhysicalPosition, PhysicalSize as Size};
use wry::{NewWindowResponse, Rect, WebContext, WebView, WebViewBuilder, WebViewBuilderExtWindows, Theme};

const HOME: &str = "https://www.youtube.com/";
/// Tells us when a video wants the whole screen.
const WATCH_FULLSCREEN: &str = "document.addEventListener('fullscreenchange', () =>
    window.ipc.postMessage(document.fullscreenElement ? 'full' : 'normal'));";
const PAUSE: &str = "document.querySelectorAll('video').forEach(v => v.pause());";
/// Height of the bar above the page; must match library.slint.
const TOP: f32 = 60.0;

pub struct Web {
    // Dropped before the context it lives in.
    view: WebView,
    _context: WebContext,
    visible: bool,
    full: bool,
    place: (i32, i32, u32, u32),
}

/// Whether a page may be shown here. Everything else belongs in the user's own browser.
fn belongs_here(url: &str) -> bool {
    if url.starts_with("about:") {
        return true;
    }
    let Some(rest) = url.strip_prefix("https://") else { return false };
    let (host, path) = rest.split_once(['/', '?', '#']).unwrap_or((rest, ""));
    let labels: Vec<_> = host.rsplit('.').collect();
    match labels[..] {
        // Links in descriptions go through this page.
        ["com", "youtube", ..] => path != "redirect" && !path.starts_with("redirect?"),
        ["be", "youtu"] => true,
        // google.com, google.gr, google.co.uk
        ["com", "google", ..] => true,
        [country, "google", ..] => country.len() == 2,
        [country, "com" | "co", "google", ..] => country.len() == 2,
        _ => false,
    }
}

fn open_outside(url: &str) {
    if !url.starts_with("https://") && !url.starts_with("http://") {
        return;
    }
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<_>>();
    let (verb, url) = (wide("open"), wide(url));
    let none = std::ptr::null();
    // SAFETY: both strings end in a zero and live through the call.
    unsafe {
        windows_sys::Win32::UI::Shell::ShellExecuteW(std::ptr::null_mut(), verb.as_ptr(), url.as_ptr(), none, none, 1);
    }
}

/// Where the page goes in a window of this size, in pixels.
fn place(window: PhysicalSize, scale: f32, full: bool) -> (i32, i32, u32, u32) {
    if full {
        return (0, 0, window.width, window.height);
    }
    let left = (crate::app::bar_width(window.width as f32 / scale) * scale).round() as u32;
    let top = (TOP * scale).round() as u32;
    (left as i32, top as i32, window.width.saturating_sub(left), window.height.saturating_sub(top))
}

impl Web {
    pub fn new(window: &slint::Window, tx: &Sender<Msg>) -> wry::Result<Self> {
        let mut context = WebContext::new(Some(store::data_dir().join("web")));
        let place = place(window.size(), window.scale_factor(), false);
        let (asked, full) = (tx.clone(), tx.clone());
        let handle = window.window_handle();
        let view = WebViewBuilder::new_with_web_context(&mut context)
            .with_url(HOME)
            .with_bounds(rect(place))
            .with_background_color((14, 16, 21, 255))
            .with_theme(Theme::Dark)
            .with_hotkeys_zoom(true)
            .with_devtools(false)
            .with_initialization_script(WATCH_FULLSCREEN)
            .with_ipc_handler(move |message| {
                let _ = full.send(Msg::WebFullscreen(message.body() == "full"));
            })
            .with_navigation_handler(|url| {
                let here = belongs_here(&url);
                if !here {
                    open_outside(&url);
                }
                here
            })
            .with_new_window_req_handler(move |url, _| {
                if belongs_here(&url) {
                    let _ = asked.send(Msg::WebOpen(url));
                } else {
                    open_outside(&url);
                }
                NewWindowResponse::Deny
            })
            .build_as_child(&handle)?;
        Ok(Self { view, _context: context, visible: true, full: false, place })
    }

    /// Called often; does nothing when nothing has changed.
    pub fn arrange(&mut self, window: &slint::Window, visible: bool, full: bool) {
        let place = place(window.size(), window.scale_factor(), full);
        self.full = full;
        if visible && place != self.place {
            self.place = place;
            note(self.view.set_bounds(rect(place)));
        }
        if visible != self.visible {
            self.visible = visible;
            if !visible {
                // It would go on playing where nobody sees it.
                self.run(PAUSE);
                note(self.view.focus_parent());
            }
            note(self.view.set_visible(visible));
            if visible {
                note(self.view.focus());
            }
        }
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    pub fn is_full(&self) -> bool {
        self.full
    }

    pub fn open(&self, url: &str) {
        note(self.view.load_url(url));
    }

    pub fn reload(&self) {
        note(self.view.reload());
    }

    pub fn step(&self, forward: bool) {
        self.run(if forward { "history.forward()" } else { "history.back()" });
    }

    fn run(&self, script: &str) {
        note(self.view.evaluate_script(script));
    }

}

fn rect((x, y, width, height): (i32, i32, u32, u32)) -> Rect {
    Rect { position: PhysicalPosition::new(x, y).into(), size: Size::new(width, height).into() }
}

fn note(result: wry::Result<()>) {
    if let Err(e) = result {
        eprintln!("web page: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_to_youtube_and_google() {
        for url in [
            "https://www.youtube.com/watch?v=aqz-KE-bpKQ",
            "https://youtube.com",
            "https://accounts.google.com/v3/signin?x=1",
            "https://accounts.google.gr/x",
            "https://accounts.google.co.uk/x",
            "about:blank",
        ] {
            assert!(belongs_here(url), "{url}");
        }
        for url in [
            "https://www.youtube.com/redirect?q=https%3A%2F%2Fexample.com",
            "https://google.evil.com/",
            "https://youtube.com.evil.example/",
            "https://notyoutube.com/",
            "https://user@evil.example/youtube.com",
            "http://www.youtube.com/",
            "file:///C:/x",
        ] {
            assert!(!belongs_here(url), "{url}");
        }
    }

    #[test]
    fn leaves_room_for_the_bars() {
        let window = PhysicalSize::new(2000, 1200);
        assert_eq!(place(window, 2.0, false), (432, 120, 1568, 1080));
        assert_eq!(place(PhysicalSize::new(800, 600), 1.0, false), (68, 60, 732, 540));
        assert_eq!(place(window, 2.0, true), (0, 0, 2000, 1200));
    }
}
