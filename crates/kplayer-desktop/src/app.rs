//! Application state. UI callbacks and worker threads only send a `Msg`; everything is
//! applied here, on the UI thread, one message at a time.

use crate::files::{self, Files};
use crate::images::{self, Images, Picture, Pixels};
use crate::menus;
use crate::overlay;
use crate::pages::{self, Layout, Page, Place, Top};
use crate::previews::Previews;
use crate::store::{self, Settings, clamp_scale};
use crate::translation::{self, Translation, With};
use crate::{Ask, Card, CardRow, ControlsWindow, Header, HeaderKind, Library, Link, LinkIcon, Player, Screen};
use crate::web::Web;
use kplayer_jellyfin::{Client, Device, Error, Item, Report, Result, Server, Session, Stream, Trickplay};
use kplayer_mpv::Mpv;
use kplayer_translate::{Cue, Update, model};
use slint::{ComponentHandle, Global, Image, Model, ModelRc, VecModel};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

const PROGRESS_EVERY: Duration = Duration::from_secs(10);
/// How long the end of an episode waits before the next one starts.
const NEXT_AFTER: Duration = Duration::from_secs(10);
/// How long to wait for the subtitle files of an episode before translating what there is.
const SUBTITLES_WITHIN: Duration = Duration::from_secs(5);
const QUICK_CONNECT_EVERY: Duration = Duration::from_secs(2);

pub enum Msg {
    // From the UI.
    Connect(String),
    ChangeServer,
    SignIn(String, String),
    SignOut,
    /// Buttons above the page of YouTube, and what the page asks for.
    WebStep { forward: bool },
    WebOpen(String),
    WebFullscreen(bool),
    /// An entry of the bar on the left.
    Go(String),
    BeginSignIn,
    Back,
    Refresh,
    Search(String),
    Open(String),
    Play { id: String, restart: bool },
    NeedImage(String),
    OpenFile(String),
    /// The program was started again; its window should be seen. Handled in main.
    Raise,
    /// Files dropped on the window together.
    Dropped(Vec<String>),
    ScaleSubs(f64),
    PlayNext,
    /// Make Greek subtitles, with the local model or with Gemini.
    Translate { local: bool },
    /// The Gemini key and model that the user typed.
    SaveKey(String, String),
    GeminiSettings,
    ForgetKey,
    FetchModel,
    /// Ends the download of the model, or else the translation.
    StopTranslating,
    /// The mouse is over this part of the seek bar, 0 to 1; below zero when it has left.
    Hover(f64),
    Stop,
    // From workers; the number tells whether the answer is still wanted.
    Connected(u64, Result<Server>, Option<Session>),
    Code(u64, String),
    SignedIn(u64, Result<Session>),
    Loaded(u64, Result<Page>),
    Image(Picture, Option<Pixels>),
    Stream(u64, Box<Item>, f64, Result<Stream>),
    Reported,
    Next(u64, Box<Item>),
    Trickplay(u64, Client, Trickplay),
    Sheet(u64, u32, Option<Pixels>),
    /// The original has been read; the file is where the translation will be.
    Translating(u64, Arc<Vec<Cue>>, PathBuf),
    Translated(u64, Update),
    ModelProgress(u32),
    ModelDone(std::result::Result<(), String>),
}

struct Visit {
    place: Place,
    page: Option<Page>,
    scroll: f32,
}

enum Slot {
    Card(usize, usize),
    Header,
}

struct NowPlaying {
    client: Client,
    stream: Stream,
    position: f64,
    paused: bool,
    started: bool,
    reported: Instant,
}

/// A video of this computer that is open.
struct Local {
    path: String,
    position: f64,
    duration: f64,
    started: bool,
}

type ReportJob = (Client, Stream, Report, f64, bool);

pub struct App {
    ui: slint::Weak<ControlsWindow>,
    tx: Sender<Msg>,
    settings: Settings,
    server: Option<Server>,
    client: Option<Client>,
    /// Why the server that is remembered could not be reached.
    offline: Option<String>,
    /// Its libraries.
    views: Vec<Item>,
    files: Files,
    local: Option<Local>,
    web: Option<Web>,
    /// Ticks until it is made, so that the window can first show what is happening.
    web_in: u8,
    /// It could not be made; tried again only when asked.
    web_failed: bool,
    web_full: bool,
    /// Bumped to abandon a sign-in in progress; shared with the thread doing it.
    sign_in: Arc<AtomicU64>,
    /// Bumped to ignore page loads that were overtaken.
    load: u64,
    /// Bumped to ignore a stream lookup that was overtaken.
    start: u64,
    history: Vec<Visit>,
    images: Images,
    items: HashMap<String, Item>,
    slots: HashMap<Picture, Vec<Slot>>,
    cards: Vec<Rc<VecModel<Card>>>,
    columns: usize,
    now: Option<NowPlaying>,
    /// Subtitle files to add once the video they came with has opened.
    waiting_subs: Vec<String>,
    pub chapters: Vec<menus::Chapter>,
    /// The episode after the one that is playing.
    next: Option<Item>,
    /// When it starts by itself; set once the current one has ended.
    next_at: Option<Instant>,
    /// It has been asked for; what is on screen stays until it is there.
    starting_next: bool,
    previews: Option<Previews>,
    hover: Option<f64>,
    translation: Option<Translation>,
    translations: u64,
    /// The next episodes are translated too, with the local model or not.
    keep_translating: Option<bool>,
    /// Since when an episode waits for that.
    translate_since: Option<Instant>,
    /// Percentage of the local model that has arrived, and the flag that stops it.
    fetching: Option<(u32, Arc<AtomicBool>)>,
    reports: Option<Sender<ReportJob>>,
    reports_done: Receiver<()>,
}

fn small(image: kplayer_jellyfin::ImageRef) -> Picture {
    Picture { image, width: images::SMALL }
}

/// Picture shown for an item: episodes outside their series page use the series poster.
fn picture(item: &Item, layout: Layout) -> Option<Picture> {
    if item.kind == "Episode" && !layout.is_wide() {
        if let (Some(id), Some(tag)) = (&item.series_id, &item.series_primary_image_tag) {
            return Some(small(kplayer_jellyfin::ImageRef { item_id: id.clone(), kind: "Primary", tag: tag.clone() }));
        }
    }
    // Movies have a poster, which does not suit a wide card.
    let landscape = item.backdrop().filter(|_| layout.is_wide() && item.kind != "Episode");
    landscape.or_else(|| item.image()).map(small)
}

/// The picture behind the top of the home page.
fn large_picture(item: &Item) -> Option<Picture> {
    item.backdrop().or_else(|| item.image()).map(|image| Picture { image, width: images::LARGE })
}

/// "S01E02 · Title"
fn episode_line(item: &Item) -> String {
    let code = item.episode_code().map(|c| format!("{c} · ")).unwrap_or_default();
    format!("{code}{}", item.title())
}

fn card(item: &Item, layout: Layout, image: Image) -> Card {
    let (title, subtitle) = match (item.kind.as_str(), layout) {
        ("Episode", Layout::Wide) => {
            let number = item.index_number.map(|n| format!("{n}. ")).unwrap_or_default();
            (format!("{number}{}", item.title()), pages::clock(item.duration()))
        }
        ("Episode", _) => (item.series_name.clone().unwrap_or_default(), episode_line(item)),
        _ => {
            let year = item.production_year.map(|y| y.to_string());
            let left = pages::remaining(item).filter(|_| layout.is_wide());
            (item.title().to_string(), year.into_iter().chain(left).collect::<Vec<_>>().join(" · "))
        }
    };
    Card {
        id: item.id.as_str().into(),
        title: title.into(),
        subtitle: subtitle.into(),
        image,
        progress: item.progress() as f32,
        played: item.played(),
    }
}

/// The bar on the left gets narrow with the window; must match library.slint.
pub fn bar_width(window: f32) -> f32 {
    if window < 900.0 { 68.0 } else { 216.0 }
}

/// How many posters fit in a line, for a window this wide.
fn columns_for(width: f32) -> usize {
    // The bar on the left, 24 px margins, 160 px cards, 16 px gaps; must match library.slint.
    (((width - bar_width(width) - 48.0 + 16.0) / (160.0 + 16.0)) as usize).max(1)
}

impl App {
    pub fn new(ui: &ControlsWindow, tx: Sender<Msg>) -> Self {
        let (reports, jobs) = channel::<ReportJob>();
        let (done, reports_done) = channel();
        let answers = tx.clone();
        // One thread, so the server sees start, progress and stop in order.
        std::thread::spawn(move || {
            for (client, stream, report, seconds, paused) in jobs {
                let result = client.report(&stream, report, seconds, paused);
                if let Err(e) = result {
                    eprintln!("playback report: {e}");
                }
                if report == Report::Stopped {
                    let _ = answers.send(Msg::Reported);
                }
            }
            let _ = done.send(());
        });
        let mut app = Self {
            ui: ui.as_weak(),
            images: Images::new(&tx),
            tx,
            settings: Settings::load(),
            server: None,
            client: None,
            offline: None,
            views: Vec::new(),
            files: Files::load(),
            local: None,
            web: None,
            web_in: 0,
            web_failed: false,
            web_full: false,
            sign_in: Arc::default(),
            load: 0,
            start: 0,
            history: Vec::new(),
            items: HashMap::new(),
            slots: HashMap::new(),
            cards: Vec::new(),
            columns: 1,
            now: None,
            waiting_subs: Vec::new(),
            chapters: Vec::new(),
            next: None,
            next_at: None,
            starting_next: false,
            previews: None,
            hover: None,
            translation: None,
            translations: 0,
            keep_translating: None,
            translate_since: None,
            fetching: None,
            reports: Some(reports),
            reports_done,
        };
        app.library(|l| l.set_server_url(app.settings.server.as_str().into()));
        if let Some(session) = app.settings.session() {
            app.show();
            app.connect(app.settings.server.clone(), Some(session));
        } else {
            app.visit(Place::Home);
        }
        app
    }

    fn library(&self, f: impl FnOnce(Library)) {
        if let Some(ui) = self.ui.upgrade() {
            f(Library::get(&ui));
        }
    }

    fn status(&self, text: &str) {
        self.library(|l| {
            l.set_busy(false);
            l.set_status(text.into());
        });
    }

    fn busy(&self) {
        self.library(|l| {
            l.set_busy(true);
            l.set_status("".into());
        });
    }

    fn message(&self, text: &str) {
        if let Some(ui) = self.ui.upgrade() {
            Player::get(&ui).set_message(text.into());
        }
    }

    fn spawn(&self, work: impl FnOnce(&Sender<Msg>) + Send + 'static) {
        let tx = self.tx.clone();
        std::thread::spawn(move || work(&tx));
    }

    pub fn handle(&mut self, msg: Msg, mpv: Option<&Mpv>) {
        match msg {
            Msg::Connect(url) => self.connect(url, None),
            Msg::Connected(n, result, session) if n == self.sign_in.load(Ordering::Relaxed) => {
                self.connected(result, session)
            }
            Msg::ChangeServer => {
                self.sign_in.fetch_add(1, Ordering::Relaxed);
                self.server = None;
                self.library(|l| l.set_screen(Screen::Connect));
                self.status("");
            }
            Msg::Code(n, code) if n == self.sign_in.load(Ordering::Relaxed) => {
                self.library(|l| l.set_code(code.into()))
            }
            Msg::SignIn(user, password) => {
                let Some(server) = self.server.clone() else { return };
                // Quick Connect keeps waiting, in case the password is wrong.
                let n = self.sign_in.load(Ordering::Relaxed);
                self.busy();
                self.spawn(move |tx| {
                    let _ = tx.send(Msg::SignedIn(n, server.sign_in(&user, &password)));
                });
            }
            Msg::SignedIn(n, result) if n == self.sign_in.load(Ordering::Relaxed) => match result {
                Ok(session) => {
                    self.sign_in.fetch_add(1, Ordering::Relaxed);
                    let Some(server) = self.server.take() else { return };
                    self.settings.remember(&server.url, &session);
                    self.enter(server.with_session(session));
                }
                Err(Error::Unauthorized) => self.status("Λάθος όνομα ή κωδικός."),
                Err(e) => self.status(&format!("Δεν έγινε σύνδεση: {e}")),
            },
            Msg::SignOut => {
                if let Some(client) = self.client.clone() {
                    self.spawn(move |_| {
                        if let Err(e) = client.sign_out() {
                            eprintln!("sign out: {e}");
                        }
                    });
                }
                self.leave("");
            }
            Msg::Go(id) => self.go(&id),
            Msg::WebStep { forward } => {
                if let Some(web) = &self.web {
                    web.step(forward);
                }
            }
            Msg::WebOpen(url) => {
                if let Some(web) = &self.web {
                    web.open(&url);
                }
            }
            Msg::WebFullscreen(full) => self.web_full = full,
            Msg::BeginSignIn => {
                self.library(|l| l.set_screen(Screen::Connect));
                self.status("");
            }
            Msg::Search(term) if !term.trim().is_empty() => {
                let term = term.trim().to_string();
                // A new search replaces the previous one instead of stacking up.
                if matches!(self.history.last(), Some(Visit { place: Place::Search(_), .. })) {
                    self.history.pop();
                }
                self.visit(Place::Search(term));
            }
            Msg::Back if self.history.len() > 1 => {
                self.history.pop();
                self.show();
                self.reload();
            }
            Msg::Refresh if self.on_web() => {
                self.web_failed = false;
                self.status("");
                if let Some(web) = &self.web {
                    web.reload();
                }
            }
            // The server may be there again.
            Msg::Refresh if self.offline.is_some() => match self.settings.session() {
                Some(session) => self.connect(self.settings.server.clone(), Some(session)),
                None => self.reload(),
            },
            Msg::Refresh => self.reload(),
            Msg::Loaded(n, result) if n == self.load => self.loaded(result),
            Msg::Open(id) => {
                let Some(item) = self.items.get(&id).cloned() else { return };
                match item.kind.as_str() {
                    "Movie" | "Series" => self.visit(Place::Title(item)),
                    _ if item.is_playable() => self.play(mpv, item, false),
                    _ => self.visit(Place::Folder(item)),
                }
            }
            Msg::Play { id, restart } => {
                if let Some(item) = self.items.get(&id).cloned() {
                    self.play(mpv, item, restart);
                }
            }
            Msg::NeedImage(id) => self.need_image(&id),
            Msg::Image(image, pixels) => {
                let (picture, dropped) = self.images.finish(image.clone(), pixels);
                if let Some(picture) = picture {
                    self.put_picture(&image, picture);
                }
                for old in dropped {
                    self.put_picture(&old, Image::default());
                }
            }
            Msg::Stream(n, item, from, result) if n == self.start => match (result, mpv) {
                (Ok(stream), Some(mpv)) => self.begin(mpv, &item, stream, from),
                (Ok(_), None) => self.status("Το mpv δεν είναι διαθέσιμο."),
                (Err(e), _) => {
                    self.starting_next = false;
                    if self.now.is_some() {
                        self.message(&format!("Δεν άνοιξε το επόμενο επεισόδιο: {e}"));
                    }
                    self.failed(e)
                }
            },
            Msg::Next(n, item) if n == self.start => self.next = Some(*item),
            Msg::Trickplay(n, client, info) if n == self.start => self.previews = Some(Previews::new(n, client, info)),
            Msg::Sheet(id, sheet, pixels) => {
                if let Some(previews) = &mut self.previews {
                    previews.arrived(id, sheet, pixels);
                }
                self.show_hover(mpv);
            }
            Msg::Hover(place) => {
                self.hover = (place >= 0.0).then_some(place);
                self.show_hover(mpv);
            }
            Msg::PlayNext => {
                if let Some(mpv) = mpv {
                    self.play_next(mpv);
                }
            }
            Msg::Translate { local } => self.translate(mpv, local),
            Msg::SaveKey(key, model) => self.save_key(mpv, key.trim(), &model),
            Msg::GeminiSettings => self.ask(Ask::Key),
            Msg::ForgetKey => {
                store::forget_gemini_key();
                self.ask(Ask::None);
            }
            Msg::FetchModel => {
                self.ask(Ask::None);
                if self.fetching.is_none() {
                    self.fetching = Some((0, translation::fetch_model(&self.tx)));
                }
            }
            Msg::StopTranslating => {
                if let Some((_, stop)) = self.fetching.take() {
                    stop.store(true, Ordering::Relaxed);
                } else if let Some(translation) = &mut self.translation {
                    translation.halt();
                }
            }
            Msg::ModelProgress(percent) => {
                if let Some(fetching) = &mut self.fetching {
                    fetching.0 = percent;
                }
            }
            Msg::ModelDone(result) => {
                self.fetching = None;
                match result {
                    // The video may have been closed while waiting.
                    Ok(()) if mpv.is_some_and(|m| m.get_bool("idle-active") == Some(false)) => self.translate(mpv, true),
                    Ok(()) => {}
                    Err(e) => self.message(&format!("Δεν κατέβηκε το μοντέλο μετάφρασης: {e}")),
                }
            }
            Msg::Translating(id, cues, file) => {
                if let Some(t) = self.translation.as_mut().filter(|t| t.id == id) {
                    t.ready(cues, file);
                }
            }
            Msg::Translated(id, update) => {
                let current = self.translation.as_mut().filter(|t| t.id == id);
                if let Some(problem) = current.and_then(|t| t.update(update)) {
                    self.message(&problem);
                }
            }
            Msg::OpenFile(path) => {
                if let Some(mpv) = mpv {
                    self.open_file(mpv, &path, Vec::new());
                }
            }
            Msg::Dropped(paths) => {
                let Some(mpv) = mpv else { return };
                let (subs, media): (Vec<_>, Vec<_>) = paths.into_iter().partition(|p| menus::is_subtitle(p));
                if let Some(path) = media.first() {
                    self.open_file(mpv, path, subs);
                } else if mpv.get_bool("idle-active") == Some(false) {
                    self.add_subs(mpv, &subs);
                } else {
                    self.message("Άνοιξε πρώτα ένα βίντεο και μετά ρίξε τους υπότιτλους.");
                }
            }
            Msg::ScaleSubs(step) => {
                self.settings.sub_scale = clamp_scale(self.settings.sub_scale + step);
                self.settings.save();
                if let Some(mpv) = mpv {
                    self.apply_sub_scale(mpv);
                }
            }
            Msg::Stop => {
                // Also forgets a video that is still being looked up.
                self.start += 1;
                if let Some(mpv) = mpv {
                    self.finish(mpv);
                }
            }
            // The server now knows the new position, so what is on screen is out of date.
            Msg::Reported if self.now.is_none() => self.reload(),
            _ => {}
        }
    }

    // ---- Signing in ----

    fn connect(&mut self, url: String, session: Option<Session>) {
        let n = self.sign_in.fetch_add(1, Ordering::Relaxed) + 1;
        self.offline = None;
        self.busy();
        self.library(|l| l.set_server_url(url.as_str().into()));
        let name = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "Windows".into());
        let device = Device { id: self.settings.device_id.clone(), name };
        self.spawn(move |tx| {
            let _ = tx.send(Msg::Connected(n, Server::connect(&url, device), session));
        });
    }

    fn connected(&mut self, result: Result<Server>, session: Option<Session>) {
        let server = match result {
            Ok(server) => server,
            Err(e) => {
                let why = format!("Δεν βρέθηκε ο server: {e}");
                if session.is_none() {
                    return self.status(&why);
                }
                // Everything else works without it.
                self.offline = Some(why);
                return if self.history.is_empty() { self.visit(Place::Home) } else { self.reload() };
            }
        };
        if let Some(session) = session {
            return self.enter(server.with_session(session));
        }
        self.server = Some(server.clone());
        self.library(|l| {
            l.set_server_name(server.name.as_str().into());
            l.set_server_url(server.url.as_str().into());
            l.set_code("".into());
            l.set_screen(Screen::Login);
        });
        self.status("");

        let (n, current) = (self.sign_in.load(Ordering::Relaxed), self.sign_in.clone());
        self.spawn(move |tx| {
            if server.quick_connect_enabled() != Ok(true) {
                return;
            }
            // Codes expire; ask for a new one whenever the server forgets the old.
            while let Ok(qc) = server.quick_connect_start() {
                let _ = tx.send(Msg::Code(n, qc.code));
                loop {
                    std::thread::sleep(QUICK_CONNECT_EVERY);
                    if current.load(Ordering::Relaxed) != n {
                        return;
                    }
                    match server.quick_connect_poll(&qc.secret) {
                        Ok(None) | Err(Error::Network(_)) => {}
                        Ok(Some(session)) => {
                            let _ = tx.send(Msg::SignedIn(n, Ok(session)));
                            return;
                        }
                        Err(_) => break,
                    }
                }
            }
            let _ = tx.send(Msg::Code(n, String::new()));
        });
    }

    fn enter(&mut self, client: Client) {
        self.library(|l| {
            l.set_user_name(client.session.user_name.as_str().into());
            l.set_screen(Screen::Browse);
        });
        self.offline = None;
        self.client = Some(client);
        self.history.clear();
        self.visit(Place::Home);
    }

    fn leave(&mut self, why: &str) {
        self.client = None;
        self.offline = (!why.is_empty()).then(|| why.to_string());
        self.views.clear();
        self.start += 1;
        self.history.clear();
        self.settings.forget();
        self.visit(Place::Home);
    }

    // ---- Browsing ----

    /// From the bar on the left: the way back leads to the home page.
    fn go(&mut self, id: &str) {
        // Leaves a sign-in that was begun.
        if self.server.take().is_some() {
            self.sign_in.fetch_add(1, Ordering::Relaxed);
        }
        self.library(|l| l.set_screen(Screen::Browse));
        let place = match id {
            "web" => Place::Web,
            id => self.views.iter().find(|v| v.id == id).cloned().map_or(Place::Home, Place::Folder),
        };
        if place == Place::Home {
            self.history.clear();
        } else {
            self.keep_scroll();
            self.history.truncate(1);
        }
        self.visit(place);
    }

    fn links(&self) -> Vec<Link> {
        let place = |v: &Visit| match &v.place {
            Place::Home => Some("home".to_string()),
            Place::Folder(item) if self.views.iter().any(|v| v.id == item.id) => Some(item.id.clone()),
            Place::Web => Some("web".into()),
            _ => None,
        };
        let current = self.history.iter().rev().find_map(place).unwrap_or_default();
        let link = |id: &str, title: &str, icon| Link { id: id.into(), title: title.into(), icon, current: id == current };
        let mut links = vec![link("home", "Αρχική", LinkIcon::Home)];
        links.extend(self.views.iter().map(|v| {
            let icon = match v.collection_type.as_deref() {
                Some("movies") => LinkIcon::Film,
                Some("tvshows") => LinkIcon::Tv,
                _ => LinkIcon::Folder,
            };
            link(&v.id, v.title(), icon)
        }));
        links.push(link("web", "YouTube", LinkIcon::Youtube));
        links
    }

    /// Notes how far the page is scrolled, before something else is drawn.
    fn keep_scroll(&mut self) {
        if let (Some(ui), Some(visit)) = (self.ui.upgrade(), self.history.last_mut()) {
            visit.scroll = Library::get(&ui).get_scroll();
        }
    }

    fn visit(&mut self, place: Place) {
        self.keep_scroll();
        self.history.push(Visit { place, page: None, scroll: 0.0 });
        self.show();
        self.reload();
    }

    fn reload(&mut self) {
        let Some(visit) = self.history.last() else { return };
        self.load += 1;
        if visit.place == Place::Web {
            return self.status("");
        }
        let (n, place, client) = (self.load, visit.place.clone(), self.client.clone());
        self.busy();
        self.spawn(move |tx| drop(tx.send(Msg::Loaded(n, pages::fetch(client.as_ref(), &place)))));
    }

    fn failed(&mut self, error: Error) {
        match error {
            Error::Unauthorized => self.leave("Η σύνδεση έληξε. Συνδέσου ξανά."),
            e => self.status(&format!("Κάτι πήγε στραβά: {e}")),
        }
    }

    fn loaded(&mut self, result: Result<Page>) {
        let mut page = match result {
            Ok(page) => page,
            Err(e) => return self.failed(e),
        };
        if let Some(views) = page.views.take() {
            self.views = views;
            self.library(|l| l.set_links(ModelRc::new(VecModel::from(self.links()))));
        }
        let empty = page.top.is_none() && page.sections.is_empty();
        let Some(visit) = self.history.last() else { return };
        let welcome = visit.place == Place::Home && empty && self.client.is_none();
        let nothing = if empty && !welcome { "Δεν βρέθηκε τίποτα." } else { "" };
        self.status(self.offline.as_deref().unwrap_or(nothing));
        self.library(|l| l.set_welcome(welcome));
        if self.history.last().is_some_and(|v| v.page.as_ref() != Some(&page)) {
            // Keep the place in the list when refreshing what is already shown.
            if self.history.last().is_some_and(|v| v.page.is_some()) {
                self.keep_scroll();
            }
            if let Some(visit) = self.history.last_mut() {
                visit.page = Some(page);
            }
            self.show();
        }
    }

    /// Draws the page on top of the history.
    fn show(&mut self) {
        self.items.clear();
        self.slots.clear();
        self.cards.clear();
        let mut rows = Vec::new();
        let mut header = Header::default();
        let (mut title, mut scroll) = (String::new(), 0.0);
        let page = self.history.last().map(|v| {
            title = v.place.title();
            scroll = v.scroll;
            v.page.clone().unwrap_or_default()
        });
        let page = page.unwrap_or_default();

        if let Some(top) = &page.top {
            header = self.header(top);
            self.cards.push(Rc::default());
            rows.push(CardRow { header: true, ..Default::default() });
        }
        for section in &page.sections {
            let per_row = match section.layout {
                Layout::Grid => self.columns,
                _ => section.items.len().max(1),
            };
            let mut heading = section.title.as_str();
            for chunk in section.items.chunks(per_row) {
                let cards: Vec<Card> = chunk
                    .iter()
                    .enumerate()
                    .map(|(column, item)| {
                        let image = picture(item, section.layout);
                        let ready = image.as_ref().and_then(|i| self.images.peek(i)).unwrap_or_default();
                        if let Some(image) = image {
                            self.slots.entry(image).or_default().push(Slot::Card(rows.len(), column));
                        }
                        self.items.insert(item.id.clone(), item.clone());
                        card(item, section.layout, ready)
                    })
                    .collect();
                let cards = Rc::new(VecModel::from(cards));
                self.cards.push(cards.clone());
                rows.push(CardRow {
                    // Only over the first line of a grid.
                    title: std::mem::take(&mut heading).into(),
                    cards: cards.into(),
                    wide: section.layout.is_wide(),
                    header: false,
                });
            }
        }
        let can_go_back = self.history.len() > 1;
        let links = self.links();
        let web = self.on_web();
        let signed_in = self.client.is_some();
        let first = self.history.last().is_some_and(|v| v.page.is_none());
        self.library(|l| {
            l.set_page_title(title.into());
            l.set_can_go_back(can_go_back);
            l.set_links(ModelRc::new(VecModel::from(links)));
            l.set_web(web);
            l.set_signed_in(signed_in);
            if first {
                l.set_welcome(false);
            }
            l.set_header(header);
            l.set_rows(ModelRc::new(VecModel::from(rows)));
            l.set_scroll(scroll);
        });
    }

    fn header(&mut self, top: &Top) -> Header {
        let mut header = match top {
            Top::Title(item, play) => {
                let year = item.production_year.map(|y| y.to_string());
                let length = (item.kind != "Series" && item.duration() > 0.0).then(|| pages::clock(item.duration()));
                Header {
                    title: item.title().into(),
                    meta: year.into_iter().chain(length).collect::<Vec<_>>().join(" · ").into(),
                    overview: item.overview.as_deref().unwrap_or("").into(),
                    ..self.play_button(play.as_ref())
                }
            }
            Top::Hero { item, play, why, more } => {
                if let Some(more) = more {
                    // The item itself, when that is what is shown, is the better known of the two.
                    self.items.entry(more.id.clone()).or_insert_with(|| more.clone());
                }
                let (title, about) = match item.kind.as_str() {
                    "Episode" => (item.series_name.clone().unwrap_or_default(), Some(episode_line(item))),
                    _ => (item.title().into(), item.production_year.map(|y| y.to_string())),
                };
                let time = pages::remaining(item).or_else(|| (item.duration() > 0.0).then(|| pages::clock(item.duration())));
                Header {
                    kind: HeaderKind::Hero,
                    title: title.into(),
                    meta: about.into_iter().chain(time).collect::<Vec<_>>().join(" · ").into(),
                    overview: item.overview.as_deref().unwrap_or("").into(),
                    why: (*why).into(),
                    more_id: more.as_ref().map(|m| m.id.as_str()).unwrap_or("").into(),
                    ..self.play_button(Some(play))
                }
            }
        };
        let wanted = match top {
            Top::Title(item, _) => item.image().map(small),
            Top::Hero { item, .. } => large_picture(item),
        };
        if let Some(wanted) = wanted {
            header.image = self.images.want(self.client.as_ref(), &wanted).unwrap_or_default();
            self.slots.entry(wanted).or_default().push(Slot::Header);
        }
        header
    }

    fn play_button(&mut self, play: Option<&pages::Play>) -> Header {
        let Some(play) = play else { return Header::default() };
        self.items.insert(play.item.id.clone(), play.item.clone());
        Header {
            play_text: play.text.as_str().into(),
            play_id: play.item.id.as_str().into(),
            can_restart: play.item.resume_position() > 0.0,
            ..Default::default()
        }
    }

    fn need_image(&mut self, id: &str) {
        let Some(item) = self.items.get(id) else { return };
        // The same item can be shown both as a poster and as a still.
        let mut wanted: Vec<_> = [Layout::Posters, Layout::Wide].iter().filter_map(|l| picture(item, *l)).collect();
        wanted.dedup();
        for image in wanted.into_iter().filter(|i| self.slots.contains_key(i)).collect::<Vec<_>>() {
            if let Some(ready) = self.images.want(self.client.as_ref(), &image) {
                self.put_picture(&image, ready);
            }
        }
    }

    fn put_picture(&self, image: &Picture, picture: Image) {
        for slot in self.slots.get(image).into_iter().flatten() {
            match slot {
                Slot::Header => self.library(|l| {
                    let mut header = l.get_header();
                    header.image = picture.clone();
                    l.set_header(header);
                }),
                Slot::Card(row, column) => {
                    let cards = &self.cards[*row];
                    if let Some(mut card) = cards.row_data(*column) {
                        if card.image != picture {
                            card.image = picture.clone();
                            cards.set_row_data(*column, card);
                        }
                    }
                }
            }
        }
    }

    /// Re-wraps grids when the window gets wider or narrower.
    pub fn set_width(&mut self, width: f32) {
        let columns = columns_for(width);
        if columns != self.columns {
            self.columns = columns;
            if !self.history.is_empty() {
                self.keep_scroll();
                self.show();
            }
        }
    }

    fn on_web(&self) -> bool {
        self.history.last().is_some_and(|v| v.place == Place::Web)
    }

    /// Shows, moves or hides the page of YouTube. Called on every tick.
    pub fn arrange_web(&mut self, video: &slint::Window, controls: &ControlsWindow) {
        let library = Library::get(controls);
        let wanted = self.on_web() && library.get_screen() == Screen::Browse && !Player::get(controls).get_has_file();
        if !wanted {
            self.web_in = 6;
            self.web_full = false;
        } else if self.web.is_none() && !self.web_failed {
            if self.web_in > 0 {
                self.web_in -= 1;
                return;
            }
            match Web::new(controls.window(), &self.tx) {
                Ok(web) => self.web = Some(web),
                Err(e) => {
                    self.web_failed = true;
                    self.status(&format!("Δεν άνοιξε η σελίδα: {e}"));
                }
            }
        }
        let Some(web) = &mut self.web else { return };
        if (wanted || web.is_visible()) && web.is_full() != self.web_full {
            video.set_fullscreen(self.web_full);
        }
        web.arrange(controls.window(), wanted, self.web_full);
    }

    // ---- Playing ----

    fn play(&mut self, mpv: Option<&Mpv>, item: Item, restart: bool) {
        if let (Some(path), Some(mpv)) = (files::path(&item), mpv) {
            return self.open_file(mpv, path, Vec::new());
        }
        let Some(client) = self.client.clone() else { return };
        if !self.starting_next {
            self.keep_translating = None;
        }
        self.start += 1;
        let n = self.start;
        let from = if restart { 0.0 } else { item.resume_position() };
        self.busy();
        self.spawn(move |tx| {
            let stream = client.stream(&item.id);
            let _ = tx.send(Msg::Stream(n, Box::new(item), from, stream));
        });
    }

    /// Notes the position of a local video, and goes on to the next episode at its end.
    fn watch_local(&mut self, mpv: &Mpv) {
        let Some(local) = self.local.as_mut().filter(|l| l.started) else { return };
        if mpv.get_bool("idle-active") == Some(true) {
            return self.stopped();
        }
        if mpv.get_bool("eof-reached") != Some(true) {
            local.position = mpv.get_f64("time-pos").unwrap_or(local.position);
            self.next_at = None;
            return;
        }
        local.position = local.duration;
        // Otherwise the last picture stays.
        let next = self.next.as_ref().and_then(files::path);
        if next.is_some_and(|n| files::is_sequel(&local.path, n)) {
            self.ended(mpv);
        }
    }

    /// Puts the window where it was the last time.
    pub fn place_window(&self, window: &slint::Window) {
        if let Some(place) = self.settings.window.filter(overlay::is_on_screen) {
            window.set_position(slint::PhysicalPosition::new(place.x, place.y));
            window.set_size(slint::PhysicalSize::new(place.width, place.height));
        }
        window.set_maximized(self.settings.maximized);
    }

    /// Notes where the window is. It is saved when the program ends.
    pub fn note_window(&mut self, window: &slint::Window, link: &overlay::Link) {
        if link.is_minimized() || window.is_fullscreen() {
            return;
        }
        self.settings.maximized = link.is_maximized();
        if !self.settings.maximized {
            let (at, size) = (window.position(), window.size());
            self.settings.window = Some(store::Place { x: at.x, y: at.y, width: size.width, height: size.height });
        }
    }

    /// What was chosen in earlier runs.
    pub fn apply_settings(&self, mpv: &Mpv) {
        self.apply_sub_scale(mpv);
        if let Err(e) = mpv.set("volume", &self.settings.volume.to_string()) {
            eprintln!("mpv: {e}");
        }
    }

    pub fn apply_sub_scale(&self, mpv: &Mpv) {
        if let Err(e) = mpv.set("sub-scale", &self.settings.sub_scale.to_string()) {
            eprintln!("mpv: {e}");
        }
    }

    fn open_file(&mut self, mpv: &Mpv, path: &str, subs: Vec<String>) {
        self.finish(mpv);
        self.start += 1;
        self.waiting_subs = subs;
        let _ = mpv.set("http-header-fields", "");
        let _ = mpv.set("force-media-title", "");
        let path = files::full(path);
        let from = self.files.position(&path);
        self.load_file(mpv, &["loadfile", &path, "replace", "-1", &format!("start={from}")]);
        if !std::path::Path::new(&path).is_file() {
            return;
        }
        let (n, current) = (self.start, path.clone());
        self.spawn(move |tx| {
            if let Some(next) = files::next(&current) {
                let _ = tx.send(Msg::Next(n, Box::new(next)));
            }
        });
        self.local = Some(Local { path, position: from, duration: 0.0, started: false });
    }

    fn add_subs(&self, mpv: &Mpv, paths: &[String]) {
        for path in paths {
            if mpv.command(&["sub-add", path, "select"]).is_err() {
                self.message(&format!("Δεν άνοιξαν οι υπότιτλοι: {path}"));
            }
        }
    }

    fn ask(&self, what: Ask) {
        if let Some(ui) = self.ui.upgrade() {
            let player = Player::get(&ui);
            player.set_gemini_model(self.settings.gemini_model.as_str().into());
            player.set_has_key(store::gemini_key().is_some());
            player.set_ask(what);
        }
    }

    fn translate(&mut self, mpv: Option<&Mpv>, local: bool) {
        let Some(mpv) = mpv else { return };
        let with = if local {
            if !model::is_ready(&store::model_dir()) {
                return if self.fetching.is_none() { self.ask(Ask::Model) };
            }
            With::Local
        } else {
            let Some(key) = store::gemini_key() else { return self.ask(Ask::Key) };
            With::Gemini { model: self.settings.gemini_model.clone(), key }
        };
        if self.translation.as_ref().is_some_and(|t| t.with == with && t.show(mpv)) {
            return;
        }
        self.message("");
        let stream = self.now.as_ref().map(|now| (&now.client, &now.stream));
        match translation::source(mpv, stream, &with) {
            Ok(source) => {
                self.translations += 1;
                let position = mpv.get_f64("time-pos").unwrap_or(0.0);
                self.translation = Some(Translation::start(self.translations, with, source, position, &self.tx));
            }
            Err(e) => self.message(&e),
        }
    }

    fn save_key(&mut self, mpv: Option<&Mpv>, key: &str, model: &str) {
        self.settings.gemini_model = store::model_name(model);
        self.settings.save();
        // Left empty, the key that is already there stays.
        if !key.is_empty() {
            if let Err(e) = store::save_gemini_key(key) {
                self.ask(Ask::None);
                return self.message(&format!("Δεν αποθηκεύτηκε το κλειδί: {e}"));
            }
        }
        if store::gemini_key().is_some() {
            self.ask(Ask::None);
            self.translate(mpv, false);
        }
    }

    /// What the translation is doing, or nothing.
    pub fn translation_status(&self) -> String {
        match &self.fetching {
            Some((percent, _)) => format!("Κατεβαίνει το μοντέλο μετάφρασης: {percent}%"),
            None => self.translation.as_ref().map(Translation::status).unwrap_or_default(),
        }
    }

    /// Called about ten times a second.
    pub fn watch_translation(&mut self, mpv: &Mpv) {
        if mpv.get_bool("idle-active") == Some(true) {
            self.translation = None;
        } else if let Some(translation) = &mut self.translation {
            translation.watch(mpv);
        }
        let (Some(since), Some(local), Some(now)) = (self.translate_since, self.keep_translating, &self.now) else { return };
        if since.elapsed() >= SUBTITLES_WITHIN || translation::have_arrived(mpv, now.stream.subtitles.len()) {
            self.translate_since = None;
            // The user may have been quicker.
            if self.translation.is_none() {
                self.translate(Some(mpv), local);
            }
        }
    }

    fn play_next(&mut self, mpv: &Mpv) {
        if let Some(item) = self.next.take() {
            // Without a translation the earlier choice stands: this episode may have had Greek subtitles.
            if let Some(t) = &self.translation {
                self.keep_translating = t.is_wanted(mpv).then_some(t.with == With::Local);
            }
            self.next_at = None;
            self.starting_next = true;
            self.play(Some(mpv), item, false);
        }
    }

    /// "S01E03 · Title", or nothing.
    pub fn next_title(&self) -> String {
        self.next.as_ref().map(episode_line).unwrap_or_default()
    }

    /// Seconds until the next episode starts by itself; 0 when it will not.
    pub fn countdown(&self) -> i32 {
        self.next_at.map_or(0, |t| t.saturating_duration_since(Instant::now()).as_secs_f64().ceil().max(1.0) as i32)
    }

    /// Looks up what comes after this item and its preview pictures, neither of which holds up the start.
    fn look_ahead(&self, client: &Client, item: &Item, source: &str) {
        let (n, item, source) = (self.start, item.clone(), source.to_string());
        let c = client.clone();
        self.spawn({
            let (client, id) = (client.clone(), item.id.clone());
            move |tx| match client.item(&id) {
                Ok(full) => {
                    if let Some(info) = full.trickplay_for(&source) {
                        let _ = tx.send(Msg::Trickplay(n, client, info));
                    }
                }
                Err(e) => eprintln!("previews: {e}"),
            }
        });
        self.spawn(move |tx| match c.next_episode(&item) {
            Ok(Some(next)) => drop(tx.send(Msg::Next(n, Box::new(next)))),
            Ok(None) => {}
            Err(e) => eprintln!("next episode: {e}"),
        });
    }

    /// The time, chapter and picture above the seek bar.
    fn show_hover(&mut self, mpv: Option<&Mpv>) {
        let (Some(ui), Some(place), Some(mpv)) = (self.ui.upgrade(), self.hover, mpv) else { return };
        let seconds = place * mpv.get_f64("duration").unwrap_or(0.0);
        let player = Player::get(&ui);
        player.set_hover_text(menus::place_text(seconds, &self.chapters).into());
        let found = self.previews.as_mut().and_then(|p| p.want(seconds, &self.tx));
        player.set_has_preview(found.is_some());
        if let Some((sheet, frame)) = found {
            player.set_preview(sheet);
            player.set_preview_x(frame.x as i32);
            player.set_preview_y(frame.y as i32);
            player.set_preview_width(frame.width as i32);
            player.set_preview_height(frame.height as i32);
        }
    }

    fn load_file(&self, mpv: &Mpv, command: &[&str]) {
        self.message("");
        let _ = mpv.set("pause", "no");
        if let Err(e) = mpv.command(command) {
            self.message(&format!("Δεν άνοιξε: {e}"));
        }
        if let Some(ui) = self.ui.upgrade() {
            ui.invoke_focus_player();
        }
    }

    fn begin(&mut self, mpv: &Mpv, item: &Item, stream: Stream, from: f64) {
        self.status("");
        self.finish(mpv);
        self.waiting_subs.clear();
        let Some(client) = self.client.clone() else { return };
        let title = match (&item.series_name, item.episode_code()) {
            (Some(series), Some(code)) => format!("{series} {code} · {}", item.title()),
            _ => item.title().to_string(),
        };
        let _ = mpv.set("http-header-fields", &client.media_header());
        let _ = mpv.set("force-media-title", &title);
        self.load_file(mpv, &["loadfile", &stream.url, "replace", "-1", &format!("start={from}")]);
        self.look_ahead(&client, item, &stream.media_source_id);
        self.now = Some(NowPlaying {
            client,
            stream,
            position: from,
            paused: false,
            started: false,
            reported: Instant::now(),
        });
    }

    fn report(&self, now: &NowPlaying, report: Report) {
        if let Some(reports) = &self.reports {
            let _ = reports.send((now.client.clone(), now.stream.clone(), report, now.position, now.paused));
        }
    }

    pub fn file_loaded(&mut self, mpv: &Mpv) {
        let subs = std::mem::take(&mut self.waiting_subs);
        self.add_subs(mpv, &subs);
        self.chapters = menus::chapters(mpv);
        if let Some(local) = &mut self.local {
            local.started = true;
            local.duration = mpv.get_f64("duration").unwrap_or(0.0);
        }
        let Some(mut now) = self.now.take() else { return };
        if !now.started {
            now.started = true;
            let preferred = now.stream.preferred_subtitle();
            for (i, s) in now.stream.subtitles.iter().enumerate() {
                let flag = if Some(i) == preferred { "select" } else { "auto" };
                if let Err(e) = mpv.command_async(&["sub-add", &s.url, flag, &s.title, &s.language]) {
                    eprintln!("subtitle: {e}");
                }
            }
            self.report(&now, Report::Started);
            if self.keep_translating.is_some() && !now.stream.has_greek() {
                self.translate_since = Some(Instant::now());
            }
        }
        self.now = Some(now);
    }

    pub fn playback_failed(&mut self) {
        self.stopped();
    }

    fn stopped(&mut self) {
        if let Some(local) = self.local.take().filter(|l| l.started) {
            self.files.note(&local.path, local.position, local.duration);
            self.files.save();
        }
        self.next = None;
        self.next_at = None;
        self.starting_next = false;
        self.previews = None;
        self.translation = None;
        self.translate_since = None;
        if let Some(now) = self.now.take() {
            if now.started {
                self.report(&now, Report::Stopped);
            }
        }
    }

    /// Ends whatever is playing and returns to the library.
    fn finish(&mut self, mpv: &Mpv) {
        self.stopped();
        let _ = mpv.command(&["stop"]);
    }

    /// Called about ten times a second.
    pub fn watch(&mut self, mpv: &Mpv) {
        self.watch_local(mpv);
        let Some(mut now) = self.now.take() else { return };
        if now.started {
            // Stopped from outside, for example with the keyboard's stop key.
            if mpv.get_bool("idle-active") == Some(true) {
                self.now = Some(now);
                return self.stopped();
            }
            now.position = mpv.get_f64("time-pos").unwrap_or(now.position);
            let paused = mpv.get_bool("pause").unwrap_or(false);
            if mpv.get_bool("eof-reached") == Some(true) {
                now.position = mpv.get_f64("duration").unwrap_or(now.position);
                self.now = Some(now);
                return self.ended(mpv);
            }
            // Going back from the end calls the next episode off.
            self.next_at = None;
            if paused != now.paused || now.reported.elapsed() >= PROGRESS_EVERY {
                now.paused = paused;
                now.reported = Instant::now();
                self.report(&now, Report::Progress);
            }
        }
        self.now = Some(now);
    }

    /// The last picture stays while the next episode counts down.
    fn ended(&mut self, mpv: &Mpv) {
        if self.starting_next {
            return;
        }
        if self.next.is_none() {
            return self.finish(mpv);
        }
        if Instant::now() >= *self.next_at.get_or_insert_with(|| Instant::now() + NEXT_AFTER) {
            self.play_next(mpv);
        }
    }

    /// Tells the server where playback stopped before the program exits.
    pub fn shut_down(&mut self, mpv: Option<&Mpv>) {
        self.stopped();
        if let Some(volume) = mpv.and_then(|m| m.get_f64("volume")) {
            self.settings.volume = volume;
        }
        self.settings.save();
        self.web = None;
        self.reports = None;
        let _ = self.reports_done.recv_timeout(Duration::from_secs(3));
    }
}

#[cfg(test)]
mod tests {
    use super::columns_for;

    #[test]
    fn fits_posters_to_width() {
        assert_eq!(columns_for(100.0), 1);
        // Two posters need 68 + 24 + 160 + 16 + 160 + 24 = 452.
        assert_eq!(columns_for(451.0), 1);
        assert_eq!(columns_for(452.0), 2);
        // The wide bar: 216 + 24 + 4 * 160 + 3 * 16 + 24 = 952.
        assert_eq!(columns_for(951.0), 3);
        assert_eq!(columns_for(952.0), 4);
    }
}
