//! The real sites of YouTube, Netflix and others inside our window, shown by the WebView2 that comes
//! with Windows. Signing in happens on their own pages; the cookies stay with this browser.

use crate::app::Msg;
use crate::store;
use slint::PhysicalSize;
use std::sync::mpsc::Sender;
use wry::dpi::{PhysicalPosition, PhysicalSize as Size};
use wry::{NewWindowResponse, Rect, WebContext, WebView, WebViewBuilder, WebViewBuilderExtWindows, Theme};

/// Tells us when a video wants the whole screen.
const WATCH_FULLSCREEN: &str = "document.addEventListener('fullscreenchange', () =>
    window.ipc.postMessage(document.fullscreenElement ? 'full' : 'normal'));";
/// Disney+ has no address for a search: the words go into the field of its own page. Where the page
/// has changed, or asks to sign in first, nothing happens.
const SEARCH_DISNEY: &str = r#"(() => {
    const term = new URLSearchParams(location.search).get('kplayer');
    if (!term || window !== top || location.hostname !== 'www.disneyplus.com') return;
    let left = 80, pressed = false;
    const timer = setInterval(() => {
        if (--left < 0) return clearInterval(timer);
        const there = location.pathname.includes('/search');
        const field = document.querySelector(there ? 'input' : 'input[type=search], input[role=searchbox]');
        if (field) {
            clearInterval(timer);
            Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(field, term);
            field.dispatchEvent(new Event('input', { bubbles: true }));
        } else if (!pressed) {
            const link = document.querySelector('a[href*="/search"]');
            if (link) { pressed = true; link.click(); }
        }
    }, 250);
})();"#;
const PAUSE: &str = "document.querySelectorAll('video').forEach(v => v.pause());";
/// Height of the bar above the page; must match library.slint.
const TOP: f32 = 60.0;
/// Height of the line about downloads, below that; must match library.slint.
const STRIP: f32 = 52.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Site {
    Youtube,
    Netflix,
    Disney,
    Stremio,
}

impl Site {
    pub const ALL: [Site; 4] = [Site::Youtube, Site::Netflix, Site::Disney, Site::Stremio];

    /// What the bar on the left calls it.
    pub fn id(self) -> &'static str {
        match self {
            Site::Youtube => "youtube",
            Site::Netflix => "netflix",
            Site::Disney => "disney",
            Site::Stremio => "stremio",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Site::Youtube => "YouTube",
            Site::Netflix => "Netflix",
            Site::Disney => "Disney+",
            Site::Stremio => "Stremio",
        }
    }

    pub fn home(self) -> &'static str {
        match self {
            Site::Youtube => "https://www.youtube.com/",
            Site::Netflix => "https://www.netflix.com/",
            Site::Disney => "https://www.disneyplus.com/",
            Site::Stremio => "https://web.stremio.com/",
        }
    }

    /// The page with what the site finds.
    pub fn search(self, term: &str) -> String {
        let start = match self {
            Site::Youtube => "https://www.youtube.com/results?search_query=",
            Site::Netflix => "https://www.netflix.com/search?q=",
            // Read by SEARCH_DISNEY.
            Site::Disney => "https://www.disneyplus.com/browse/home?kplayer=",
            Site::Stremio => "https://web.stremio.com/#/search?search=",
        };
        format!("{start}{}", encoded(term))
    }
}

pub struct Web {
    site: Site,
    // Dropped before the context it lives in.
    view: WebView,
    _context: WebContext,
    visible: bool,
    full: bool,
    place: (i32, i32, u32, u32),
}

/// For use inside an address.
fn encoded(text: &str) -> String {
    let byte = |b: u8| match b {
        b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => char::from(b).to_string(),
        _ => format!("%{b:02X}"),
    };
    text.bytes().map(byte).collect()
}

/// Whether a page may be shown here. Everything else belongs in the user's own browser.
fn belongs_here(site: Site, url: &str) -> bool {
    if url.starts_with("about:") {
        return true;
    }
    let Some(rest) = url.strip_prefix("https://") else { return false };
    let (host, path) = rest.split_once(['/', '?', '#']).unwrap_or((rest, ""));
    let labels: Vec<_> = host.rsplit('.').collect();
    match site {
        Site::Youtube => {}
        Site::Netflix => return matches!(labels[..], ["com", "netflix", ..]),
        Site::Disney => return matches!(labels[..], ["com", "disneyplus", ..]),
        // Its other pages, such as signing in with Facebook, are meant for a window of their own.
        Site::Stremio => return matches!(labels[..], ["com", "stremio", "web"] | ["io", "strem", "app"]),
    }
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

pub fn open_outside(url: &str) {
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
fn place(window: PhysicalSize, scale: f32, full: bool, strip: bool) -> (i32, i32, u32, u32) {
    if full {
        return (0, 0, window.width, window.height);
    }
    let left = (crate::app::bar_width(window.width as f32 / scale) * scale).round() as u32;
    let top = ((TOP + if strip { STRIP } else { 0.0 }) * scale).round() as u32;
    (left as i32, top as i32, window.width.saturating_sub(left), window.height.saturating_sub(top))
}

impl Web {
    pub fn new(site: Site, url: &str, window: &slint::Window, tx: &Sender<Msg>) -> wry::Result<Self> {
        let mut context = WebContext::new(Some(store::data_dir().join("web")));
        let place = place(window.size(), window.scale_factor(), false, false);
        let (asked, full) = (tx.clone(), tx.clone());
        let handle = window.window_handle();
        let view = WebViewBuilder::new_with_web_context(&mut context)
            .with_url(url)
            .with_bounds(rect(place))
            .with_background_color((14, 16, 21, 255))
            .with_theme(Theme::Dark)
            .with_hotkeys_zoom(true)
            .with_devtools(false)
            .with_initialization_script(WATCH_FULLSCREEN)
            .with_initialization_script(if site == Site::Disney { SEARCH_DISNEY } else { "" })
            .with_ipc_handler(move |message| {
                let _ = full.send(Msg::WebFullscreen(site, message.body() == "full"));
            })
            .with_navigation_handler(move |url| {
                let here = belongs_here(site, &url);
                if !here {
                    open_outside(&url);
                }
                here
            })
            .with_new_window_req_handler(move |url, _| {
                if belongs_here(site, &url) {
                    let _ = asked.send(Msg::WebOpen(site, url));
                } else {
                    open_outside(&url);
                }
                NewWindowResponse::Deny
            })
            .build_as_child(&handle)?;
        Ok(Self { site, view, _context: context, visible: true, full: false, place })
    }

    /// Called often; does nothing when nothing has changed.
    pub fn arrange(&mut self, window: &slint::Window, visible: bool, full: bool, strip: bool) {
        let place = place(window.size(), window.scale_factor(), full, strip);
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

    pub fn site(&self) -> Site {
        self.site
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

    /// The address of what is on screen.
    pub fn url(&self) -> String {
        self.view.url().unwrap_or_default()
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
            assert!(belongs_here(Site::Youtube, url), "{url}");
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
            assert!(!belongs_here(Site::Youtube, url), "{url}");
        }
    }

    #[test]
    fn keeps_to_netflix() {
        for url in ["https://www.netflix.com/gr-en/login", "https://help.netflix.com/", "https://netflix.com", "about:blank"] {
            assert!(belongs_here(Site::Netflix, url), "{url}");
        }
        for url in [
            "https://www.youtube.com/",
            "https://netflix.com.evil.example/",
            "https://notnetflix.com/",
            "http://www.netflix.com/",
        ] {
            assert!(!belongs_here(Site::Netflix, url), "{url}");
        }
        assert!(!belongs_here(Site::Youtube, "https://www.netflix.com/"));
    }

    #[test]
    fn keeps_to_disney_and_stremio() {
        assert!(belongs_here(Site::Disney, "https://www.disneyplus.com/identity/login"));
        assert!(!belongs_here(Site::Disney, "https://disneyplus.com.evil.example/"));
        assert!(belongs_here(Site::Stremio, "https://web.stremio.com/#/board"));
        assert!(!belongs_here(Site::Stremio, "https://www.strem.io/login-fb/x"));
        assert!(!belongs_here(Site::Stremio, "https://www.stremio.com/warning#https%3A%2F%2Fexample.com"));
    }

    #[test]
    fn searches_stay_on_their_site() {
        for site in Site::ALL {
            let url = site.search("Τι & πώς?");
            assert!(url.ends_with("=%CE%A4%CE%B9%20%26%20%CF%80%CF%8E%CF%82%3F"), "{url}");
            assert!(belongs_here(site, &url) && belongs_here(site, site.home()), "{url}");
        }
    }

    #[test]
    fn leaves_room_for_the_bars() {
        let window = PhysicalSize::new(2000, 1200);
        assert_eq!(place(window, 2.0, false, false), (432, 120, 1568, 1080));
        assert_eq!(place(window, 2.0, false, true), (432, 224, 1568, 976));
        assert_eq!(place(PhysicalSize::new(800, 600), 1.0, false, false), (68, 60, 732, 540));
        assert_eq!(place(window, 2.0, true, true), (0, 0, 2000, 1200));
    }
}
