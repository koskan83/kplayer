//! The real sites of YouTube, Netflix and others inside our window, shown by the WebView2 that comes
//! with Windows. Signing in happens on their own pages; the cookies stay with this browser.

use crate::app::Msg;
use crate::store;
use kplayer_jellyfin::Item;
use serde::Deserialize;
use slint::PhysicalSize;
use std::collections::HashMap;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};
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
/// Tells whether the user is signed in, and reads what a site has found.
const SITES: &str = include_str!("sites.js");
/// How long a site may take to find something.
const FIND_WITHIN: Duration = Duration::from_secs(25);
/// Results taken from one site.
const MOST: usize = 30;
/// The kind of an item that is a page of a site.
pub const PAGE: &str = "Page";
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
    Prime,
    Ertflix,
    Stremio,
}

impl Site {
    pub const ALL: [Site; 6] = [Site::Youtube, Site::Netflix, Site::Disney, Site::Prime, Site::Ertflix, Site::Stremio];

    /// What the bar on the left calls it.
    pub fn id(self) -> &'static str {
        match self {
            Site::Youtube => "youtube",
            Site::Netflix => "netflix",
            Site::Disney => "disney",
            Site::Prime => "prime",
            Site::Ertflix => "ertflix",
            Site::Stremio => "stremio",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Site::Youtube => "YouTube",
            Site::Netflix => "Netflix",
            Site::Disney => "Disney+",
            Site::Prime => "Prime Video",
            Site::Ertflix => "ERTFLIX",
            Site::Stremio => "Stremio",
        }
    }

    pub fn home(self) -> &'static str {
        match self {
            Site::Youtube => "https://www.youtube.com/",
            Site::Netflix => "https://www.netflix.com/",
            Site::Disney => "https://www.disneyplus.com/",
            Site::Prime => "https://www.primevideo.com/",
            Site::Ertflix => "https://www.ertflix.gr/",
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
            Site::Prime => "https://www.primevideo.com/search?phrase=",
            // Read by search_ertflix.js.
            Site::Ertflix => "https://www.ertflix.gr/#/search?kplayer=",
            Site::Stremio => "https://web.stremio.com/#/search?search=",
        };
        format!("{start}{}", encoded(term))
    }

    /// Their pages never say that somebody is signed in; what they find they show to everyone, so they
    /// are asked either way.
    pub fn is_open(self) -> bool {
        matches!(self, Site::Prime | Site::Ertflix)
    }

    /// Where it shows whether the user is signed in, without telling it what is searched for.
    fn door(self) -> &'static str {
        match self {
            // The first page of the others is the same for everyone, or leads on by itself.
            Site::Disney => "https://www.disneyplus.com/browse/home",
            _ => self.home(),
        }
    }

    /// What types the words of a search, where the site has no address for one.
    fn search_script(self) -> &'static str {
        match self {
            Site::Disney => SEARCH_DISNEY,
            Site::Ertflix => include_str!("search_ertflix.js"),
            _ => "",
        }
    }

    /// The site and the address behind an item that one of them has found.
    pub fn of(item: &Item) -> Option<(Site, &str)> {
        let site = Site::ALL.into_iter().find(|s| item.collection_type.as_deref() == Some(s.id()))?;
        (item.kind == PAGE).then_some((site, item.id.as_str()))
    }
}

#[derive(Deserialize)]
struct Answer {
    items: Vec<Entry>,
}

#[derive(Deserialize)]
struct Entry {
    title: String,
    #[serde(default)]
    about: String,
    url: String,
    #[serde(default)]
    image: Option<String>,
}

/// What a page says it has found. It is only believed about its own site.
fn answer(site: Site, text: &str) -> Option<Vec<Item>> {
    let answer: Answer = serde_json::from_str(text).ok()?;
    let good = answer.items.into_iter().filter(|e| e.url.starts_with("https://") && belongs_here(site, &e.url));
    let item = |e: Entry| {
        let image = e.image.filter(|i| i.starts_with("https://"));
        Item {
            id: e.url,
            name: Some(e.title.trim().into()),
            kind: PAGE.into(),
            collection_type: Some(site.id().into()),
            overview: Some(e.about),
            image_tags: image.map(|i| HashMap::from([("Primary".into(), i)])),
            ..Default::default()
        }
    };
    Some(good.take(MOST).map(item).collect())
}

/// A page that nobody sees, where a site is searched the way the user would.
pub struct Finder {
    site: Site,
    // Dropped before the context it lives in.
    view: WebView,
    _context: WebContext,
    /// The page with the results, until it is known that the user is signed in.
    then: Option<String>,
    until: Instant,
}

impl Finder {
    /// `known`: the user is signed in there, as far as we know. `search` comes back with the answers.
    pub fn new(site: Site, term: &str, known: bool, search: u64, window: &slint::Window, tx: &Sender<Msg>) -> wry::Result<Self> {
        let mut context = WebContext::new(Some(store::data_dir().join("web")));
        let results = site.search(term);
        let (url, then) = if known || site.is_open() { (results, None) } else { (site.door().into(), Some(results)) };
        let tx = tx.clone();
        let handle = window.window_handle();
        // Beside the window instead of hidden: hidden pages do not finish drawing themselves.
        let size = window.size();
        let place = (size.width.max(1) as i32 + 100, 0, 1280, 1000);
        let view = WebViewBuilder::new_with_web_context(&mut context)
            .with_url(&url)
            .with_bounds(rect(place))
            .with_focused(false)
            .with_theme(Theme::Dark)
            .with_hotkeys_zoom(true)
            .with_devtools(false)
            .with_initialization_script(format!("({SITES})(true, {});", site.is_open()))
            .with_initialization_script(site.search_script())
            .with_ipc_handler(move |message| {
                let _ = match message.body().as_str() {
                    "in" => tx.send(Msg::FinderSigned(search, site, true)),
                    "out" if site.is_open() => Ok(()),
                    "out" => tx.send(Msg::FinderSigned(search, site, false)),
                    text => match answer(site, text) {
                        Some(items) => tx.send(Msg::Found(search, site, items)),
                        None => Ok(()),
                    },
                };
            })
            .with_navigation_handler(move |url| belongs_here(site, &url))
            .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
            .with_download_started_handler(|_, _| false)
            .build_as_child(&handle)?;
        Ok(Self { site, view, _context: context, then, until: Instant::now() + FIND_WITHIN })
    }

    pub fn site(&self) -> Site {
        self.site
    }

    pub fn is_late(&self) -> bool {
        Instant::now() > self.until
    }

    /// Goes on to the results, once the user turns out to be signed in.
    pub fn signed_in(&mut self) {
        if let Some(url) = self.then.take() {
            note(self.view.load_url(&url));
        }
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
    // example.com, example.gr, example.co.uk
    let any_country = |name: &str| match labels[..] {
        ["com", n, ..] => n == name,
        [country, n, ..] if n == name => country.len() == 2,
        [country, "com" | "co", n, ..] => n == name && country.len() == 2,
        _ => false,
    };
    match site {
        Site::Youtube => {}
        Site::Netflix => return matches!(labels[..], ["com", "netflix", ..]),
        Site::Disney => return matches!(labels[..], ["com", "disneyplus", ..]),
        // Signing in happens at Amazon; the shop itself stays out.
        Site::Prime => {
            let sign_in = ["ap/", "ax/", "gp/video"].iter().any(|p| path.starts_with(p));
            return matches!(labels[..], ["com", "primevideo", ..]) || any_country("amazon") && sign_in;
        }
        Site::Ertflix => return matches!(labels[..], ["gr", "ertflix", ..]),
        // Its other pages, such as signing in with Facebook, are meant for a window of their own.
        Site::Stremio => return matches!(labels[..], ["com", "stremio", "web"] | ["io", "strem", "app"]),
    }
    match labels[..] {
        // Links in descriptions go through this page.
        ["com", "youtube", ..] => path != "redirect" && !path.starts_with("redirect?"),
        ["be", "youtu"] => true,
        _ => any_country("google"),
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
            .with_initialization_script(site.search_script())
            .with_initialization_script(format!("({SITES})(false);"))
            .with_ipc_handler(move |message| {
                let _ = match message.body().as_str() {
                    "in" => full.send(Msg::WebSigned(site, true)),
                    "out" => full.send(Msg::WebSigned(site, false)),
                    what => full.send(Msg::WebFullscreen(site, what == "full")),
                };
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
    fn keeps_to_prime_video() {
        for url in [
            "https://www.primevideo.com/detail/0Q",
            "https://eu.primevideo.com/auth/return?_t=1",
            "https://www.amazon.com/ap/signin?x=1",
            "https://www.amazon.co.uk/ap/signin",
            "https://www.amazon.de/gp/video/storefront",
        ] {
            assert!(belongs_here(Site::Prime, url), "{url}");
        }
        for url in [
            "https://www.amazon.de/",
            "https://www.amazon.com/gp/cart",
            "https://primevideo.com.evil.example/",
            "https://amazon.evil.example/ap/signin",
            "http://www.primevideo.com/",
        ] {
            assert!(!belongs_here(Site::Prime, url), "{url}");
        }
    }

    #[test]
    fn keeps_to_ertflix() {
        assert!(belongs_here(Site::Ertflix, "https://www.ertflix.gr/#/details/ERT_M002243"));
        assert!(!belongs_here(Site::Ertflix, "https://www.ert.gr/cookies/"));
        assert!(!belongs_here(Site::Ertflix, "https://ertflix.gr.evil.example/"));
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
    fn believes_a_site_only_about_itself() {
        let text = r#"{"items": [
            {"title": " Α ", "about": "Κανάλι · 1:00", "url": "https://www.youtube.com/watch?v=a", "image": "https://i.ytimg.com/a.jpg"},
            {"title": "Β", "url": "https://www.youtube.com/watch?v=b", "image": "file:///C:/x.png"},
            {"title": "Γ", "url": "https://evil.example/"},
            {"title": "Δ", "url": "about:blank"}
        ]}"#;
        let items = answer(Site::Youtube, text).unwrap();
        assert_eq!(items.iter().map(Item::title).collect::<Vec<_>>(), ["Α", "Β"]);
        assert_eq!(Site::of(&items[0]), Some((Site::Youtube, "https://www.youtube.com/watch?v=a")));
        assert_eq!(items[0].image_tags.as_ref().unwrap()["Primary"], "https://i.ytimg.com/a.jpg");
        assert!(items[1].image_tags.is_none());
        assert_eq!(answer(Site::Youtube, r#"{"items": []}"#), Some(vec![]));
        assert_eq!(answer(Site::Youtube, "normal"), None);
        assert_eq!(Site::of(&Item { kind: "Movie".into(), ..Default::default() }), None);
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
