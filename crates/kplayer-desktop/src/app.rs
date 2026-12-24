//! Application state. UI callbacks and worker threads only send a `Msg`; everything is
//! applied here, on the UI thread, one message at a time.

use crate::download::{self, Job, Quality, Target};
use crate::files::{self, Files};
use crate::images::{self, Images, Picture, Pixels};
use crate::menus;
use crate::overlay;
use crate::pages::{self, Failure, Layout, Page, Place, Top};
use crate::previews::Previews;
use crate::sources::{Client, Sources};
use crate::store::{self, Settings, clamp_scale};
use crate::translation::{self, Translation, With};
use crate::{Ask, Card, CardRow, ControlsWindow, DownloadStage, Header, HeaderKind, Library, Link, LinkIcon, Player, Screen};
use crate::web::{self, Site, Web};
use kplayer_jellyfin::{Device, Error, Item, Report, Result, Server, Session, Stream, Trickplay};
use kplayer_mpv::Mpv;
use kplayer_plex::{Account, Found, PLEX_TV};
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
/// Where the code of Plex is typed.
const PLEX_LINK: &str = "https://plex.tv/link";
const QUICK_CONNECT_EVERY: Duration = Duration::from_secs(2);

pub enum Msg {
    // From the UI.
    Connect(String),
    ChangeServer,
    SignIn(String, String),
    SignOut,
    BeginPlex,
    OpenPlexLink,
    SignOutPlex,
    /// Buttons above the page of a site, and what the page asks for.
    WebStep { forward: bool },
    WebOpen(Site, String),
    WebFullscreen(Site, bool),
    /// An entry of the bar on the left.
    Go(String),
    BeginSignIn,
    Back,
    Refresh,
    Search(String),
    /// The same words, on the page of a site.
    SearchSite(String),
    Open(String),
    Play { id: String, restart: bool },
    NeedImage(String),
    OpenFile(String),
    /// The program was started again; its window should be seen. Handled in main.
    Raise,
    /// Files dropped on the window together.
    Dropped(Vec<String>),
    ScaleSubs(f64),
    /// The line about saving a video from YouTube.
    BeginDownload,
    StartDownload { quality: i32, whole: bool },
    /// Also stops the one in progress.
    CloseDownload,
    DownloadFolder(String),
    ShowDownload,
    PlayDownload,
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
    PlexCode(u64, Result<String>),
    PlexSignedIn(u64, Session),
    PlexFound(u64, Result<Found>),
    Loaded(u64, std::result::Result<Page, Failure>),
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
    Download(u64, download::Update),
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
    sources: Sources,
    /// The account at plex.tv, also while its servers are not there.
    plex: Option<Session>,
    /// Bumped to abandon a sign-in to Plex, or a search for its servers.
    plex_sign_in: Arc<AtomicU64>,
    /// Why servers of Plex are missing.
    plex_problem: Option<String>,
    /// A page came without everything that belongs to it.
    incomplete: bool,
    /// Why the server that is remembered could not be reached.
    offline: Option<String>,
    /// The libraries of all servers.
    views: Vec<Item>,
    files: Files,
    local: Option<Local>,
    /// The sites that were opened; each keeps its page while another is shown.
    webs: Vec<Web>,
    /// Where the next one starts, if not at the home page of its site.
    web_url: Option<String>,
    /// Ticks until one is made, so that the window can first show what is happening.
    web_in: u8,
    /// It could not be made; tried again only when asked.
    web_failed: bool,
    web_full: bool,
    download: Option<Job>,
    /// Bumped with every download.
    downloads: u64,
    /// What the last one has saved.
    downloaded: Vec<PathBuf>,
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
            sources: Sources::default(),
            plex: None,
            plex_sign_in: Arc::default(),
            plex_problem: None,
            incomplete: false,
            offline: None,
            views: Vec::new(),
            files: Files::load(),
            local: None,
            webs: Vec::new(),
            web_url: None,
            web_in: 0,
            web_failed: false,
            web_full: false,
            download: None,
            downloads: 0,
            downloaded: Vec::new(),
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
        app.show_download_folder();
        app.plex = app.settings.plex_session();
        let jellyfin = app.settings.session();
        if jellyfin.is_none() && app.plex.is_none() {
            app.visit(Place::Home);
            return app;
        }
        app.show();
        if let Some(session) = jellyfin {
            app.connect(app.settings.server.clone(), Some(session));
        }
        app.find_plex();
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
                if let Some(client) = self.sources.jellyfin.clone() {
                    self.spawn(move |_| {
                        if let Err(e) = client.sign_out() {
                            eprintln!("sign out: {e}");
                        }
                    });
                }
                self.leave("");
            }
            Msg::BeginPlex => self.begin_plex(),
            Msg::OpenPlexLink => web::open_outside(PLEX_LINK),
            Msg::PlexCode(n, result) if n == self.plex_sign_in.load(Ordering::Relaxed) => match result {
                Ok(code) => {
                    self.library(|l| l.set_plex_code(code.into()));
                    self.status("");
                }
                Err(e) => {
                    self.library(|l| l.set_plex_code("".into()));
                    self.status(&format!("Δεν ήρθε κωδικός από το plex.tv: {e}"));
                }
            },
            Msg::PlexSignedIn(n, session) if n == self.plex_sign_in.load(Ordering::Relaxed) => {
                self.settings.remember_plex(&session);
                self.plex = Some(session);
                self.library(|l| l.set_screen(Screen::Browse));
                self.history.clear();
                self.show();
                self.find_plex();
            }
            Msg::PlexFound(n, result) if n == self.plex_sign_in.load(Ordering::Relaxed) => self.plex_found(result),
            Msg::SignOutPlex => {
                if let Some(session) = self.plex.clone() {
                    let account = self.account();
                    self.spawn(move |_| {
                        if let Err(e) = account.sign_out(&session) {
                            eprintln!("sign out of Plex: {e}");
                        }
                    });
                }
                self.leave_plex(None);
                self.history.clear();
                self.visit(Place::Home);
            }
            Msg::Go(id) => self.go(&id),
            Msg::WebStep { forward } => {
                if let Some(web) = self.web() {
                    web.step(forward);
                }
            }
            Msg::WebOpen(site, url) => {
                if let Some(web) = self.webs.iter().find(|w| w.site() == site) {
                    web.open(&url);
                }
            }
            Msg::WebFullscreen(site, full) => {
                if self.site() == Some(site) {
                    self.web_full = full;
                }
            }
            Msg::BeginSignIn => {
                self.abandon_plex_code();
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
            Msg::SearchSite(id) => {
                let Some(Visit { place: Place::Search(term), .. }) = self.history.last() else { return };
                let Some(site) = Site::ALL.into_iter().find(|s| s.id() == id) else { return };
                let url = site.search(term);
                self.visit(Place::Web(site));
                match self.web() {
                    Some(web) => web.open(&url),
                    None => self.web_url = Some(url),
                }
            }
            Msg::Back if self.history.len() > 1 => {
                self.history.pop();
                self.show();
                self.reload();
            }
            Msg::Refresh if self.site().is_some() => {
                self.web_failed = false;
                self.status("");
                if let Some(web) = self.web() {
                    web.reload();
                }
            }
            Msg::Refresh => {
                // The servers may be there again, or somewhere else.
                let jellyfin = self.settings.session().filter(|_| self.offline.is_some());
                let plex = self.plex.is_some() && (self.plex_problem.is_some() || self.incomplete);
                if plex {
                    self.find_plex();
                }
                match jellyfin {
                    Some(session) => self.connect(self.settings.server.clone(), Some(session)),
                    None if !plex => self.reload(),
                    None => {}
                }
            }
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
                    self.failed(Failure { jellyfin: self.sources.of(&item.id).is_some_and(|c| c.is_jellyfin()), error: e })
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
            Msg::BeginDownload => self.download_stage(DownloadStage::Choose),
            Msg::StartDownload { quality, whole } => self.start_download(Quality::from_index(quality), whole),
            Msg::CloseDownload => {
                self.download = None;
                self.download_stage(DownloadStage::None);
            }
            Msg::DownloadFolder(path) => {
                self.settings.downloads = path;
                self.settings.save();
                self.show_download_folder();
            }
            Msg::ShowDownload => {
                let last = self.downloaded.last().and_then(|f| f.parent()).map(PathBuf::from);
                download::show_folder(&last.unwrap_or_else(|| self.download_folder()));
            }
            Msg::PlayDownload => {
                if let (Some(mpv), Some(file)) = (mpv, self.downloaded.first()) {
                    let file = file.to_string_lossy().into_owned();
                    self.open_file(mpv, &file, Vec::new());
                }
            }
            Msg::Download(n, update) if n == self.downloads && self.download.is_some() => self.download_update(update),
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

    fn device(&self) -> Device {
        let name = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "Windows".into());
        Device { id: self.settings.device_id.clone(), name }
    }

    fn connect(&mut self, url: String, session: Option<Session>) {
        let n = self.sign_in.fetch_add(1, Ordering::Relaxed) + 1;
        self.offline = None;
        self.busy();
        self.library(|l| l.set_server_url(url.as_str().into()));
        let device = self.device();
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
                return self.arrived();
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

    fn enter(&mut self, client: kplayer_jellyfin::Client) {
        let mut new = false;
        self.library(|l| {
            l.set_user_name(client.session.user_name.as_str().into());
            new = l.get_screen() == Screen::Login;
            if new {
                l.set_screen(Screen::Browse);
            }
        });
        if new {
            self.history.clear();
        }
        self.offline = None;
        self.sources.jellyfin = Some(client);
        self.arrived();
    }

    /// A server is there, or is known not to be. Whoever is already looking at something stays there.
    fn arrived(&mut self) {
        if self.history.is_empty() {
            return self.visit(Place::Home);
        }
        let links = self.links();
        let signed_in = !self.sources.is_empty();
        let (jellyfin, plex) = (self.sources.jellyfin.is_some(), self.plex.is_some());
        self.library(|l| {
            l.set_links(ModelRc::new(VecModel::from(links)));
            l.set_signed_in(signed_in);
            l.set_jellyfin(jellyfin);
            l.set_plex(plex);
        });
        self.reload();
    }

    // ---- Plex ----

    fn account(&self) -> Account {
        Account::new(&store::address("KPLAYER_PLEX_URL", PLEX_TV), self.device())
    }

    /// Shows a code and waits until it has been typed at plex.tv/link.
    fn begin_plex(&mut self) {
        self.abandon_sign_in();
        let n = self.plex_sign_in.fetch_add(1, Ordering::Relaxed) + 1;
        self.library(|l| {
            l.set_plex_code("".into());
            l.set_screen(Screen::Plex);
        });
        self.busy();
        let (account, current) = (self.account(), self.plex_sign_in.clone());
        self.spawn(move |tx| {
            // Codes expire; then there is a new one.
            loop {
                let pin = match account.pin_start() {
                    Ok(pin) => pin,
                    Err(e) => return drop(tx.send(Msg::PlexCode(n, Err(e)))),
                };
                let _ = tx.send(Msg::PlexCode(n, Ok(pin.code.clone())));
                loop {
                    std::thread::sleep(QUICK_CONNECT_EVERY);
                    if current.load(Ordering::Relaxed) != n {
                        return;
                    }
                    match account.pin_poll(&pin) {
                        Ok(None) | Err(Error::Network(_)) => {}
                        Ok(Some(session)) => return drop(tx.send(Msg::PlexSignedIn(n, session))),
                        Err(_) => break,
                    }
                }
            }
        });
    }

    /// Leaves the page with the code, if that is what is shown.
    fn abandon_plex_code(&mut self) {
        let shown = self.ui.upgrade().is_some_and(|ui| Library::get(&ui).get_screen() == Screen::Plex);
        if shown {
            self.plex_sign_in.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Leaves a sign-in to Jellyfin that was begun.
    fn abandon_sign_in(&mut self) {
        if self.server.take().is_some() {
            self.sign_in.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Looks up where the servers of the account are.
    fn find_plex(&mut self) {
        let Some(session) = self.plex.clone() else { return };
        let n = self.plex_sign_in.fetch_add(1, Ordering::Relaxed) + 1;
        self.busy();
        let account = self.account();
        self.spawn(move |tx| drop(tx.send(Msg::PlexFound(n, account.servers(&session)))));
    }

    fn plex_found(&mut self, result: Result<Found>) {
        match result {
            Ok(found) => {
                self.plex_problem = if !found.silent.is_empty() {
                    Some(format!("Δεν απάντησε ο Plex server: {}", found.silent.join(", ")))
                } else if found.clients.is_empty() {
                    Some("Ο λογαριασμός Plex δεν έχει διαθέσιμο server.".into())
                } else {
                    None
                };
                self.sources.plex = found.clients;
            }
            Err(Error::Unauthorized) => self.leave_plex(Some("Η σύνδεση με το Plex έληξε. Συνδέσου ξανά.")),
            Err(e) => self.plex_problem = Some(format!("Δεν βρέθηκαν οι Plex servers: {e}")),
        }
        self.arrived();
    }

    fn leave_plex(&mut self, why: Option<&str>) {
        self.plex_sign_in.fetch_add(1, Ordering::Relaxed);
        self.start += 1;
        self.plex = None;
        self.plex_problem = why.map(Into::into);
        self.sources.plex.clear();
        self.views.retain(|v| !v.id.starts_with(kplayer_plex::ID));
        self.settings.forget_plex();
    }

    fn leave(&mut self, why: &str) {
        self.sources.jellyfin = None;
        self.offline = (!why.is_empty()).then(|| why.to_string());
        self.views.retain(|v| v.id.starts_with(kplayer_plex::ID));
        self.start += 1;
        self.history.clear();
        self.settings.forget();
        self.visit(Place::Home);
    }

    // ---- Browsing ----

    /// From the bar on the left: the way back leads to the home page.
    fn go(&mut self, id: &str) {
        self.abandon_sign_in();
        self.abandon_plex_code();
        self.library(|l| l.set_screen(Screen::Browse));
        let place = match Site::ALL.into_iter().find(|s| s.id() == id) {
            Some(site) => Place::Web(site),
            None => self.views.iter().find(|v| v.id == id).cloned().map_or(Place::Home, Place::Folder),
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
            Place::Web(site) => Some(site.id().into()),
            _ => None,
        };
        let current = self.history.iter().rev().find_map(place).unwrap_or_default();
        let link = |id: &str, title: &str, icon| {
            Link { id: id.into(), title: title.into(), icon, current: id == current, heading: "".into() }
        };
        // With several servers, their names stand above their libraries.
        let several = self.sources.all().len() > 1;
        let mut last = String::new();
        let mut links = vec![link("home", "Αρχική", LinkIcon::Home)];
        links.extend(self.views.iter().map(|v| {
            let icon = match v.collection_type.as_deref() {
                Some("movies") => LinkIcon::Film,
                Some("tvshows") => LinkIcon::Tv,
                _ => LinkIcon::Folder,
            };
            let mut link = link(&v.id, v.title(), icon);
            let from = self.sources.of(&v.id).map(|c| c.label()).unwrap_or_default();
            if several && from != last {
                link.heading = from.as_str().into();
                last = from;
            }
            link
        }));
        links.extend(Site::ALL.map(|site| {
            let mut link = link(site.id(), site.title(), site_icon(site));
            // Otherwise they would seem to belong to the last server.
            if several && site == Site::ALL[0] {
                link.heading = "Σελίδες".into();
            }
            link
        }));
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
        self.web_url = None;
        self.history.push(Visit { place, page: None, scroll: 0.0 });
        self.show();
        self.reload();
    }

    fn reload(&mut self) {
        let Some(visit) = self.history.last() else { return };
        self.load += 1;
        if matches!(visit.place, Place::Web(_)) {
            return self.status("");
        }
        let (n, place, sources) = (self.load, visit.place.clone(), self.sources.clone());
        self.busy();
        self.spawn(move |tx| drop(tx.send(Msg::Loaded(n, pages::fetch(&sources, &place)))));
    }

    fn failed(&mut self, failure: Failure) {
        self.incomplete = true;
        match failure {
            Failure { jellyfin: true, error: Error::Unauthorized } => self.leave("Η σύνδεση έληξε. Συνδέσου ξανά."),
            Failure { error, .. } => self.status(&format!("Κάτι πήγε στραβά: {error}")),
        }
    }

    fn loaded(&mut self, result: std::result::Result<Page, Failure>) {
        let mut page = match result {
            Ok(page) => page,
            Err(e) => return self.failed(e),
        };
        let problem = page.problem.take();
        self.incomplete = problem.is_some();
        if let Some(views) = page.views.take() {
            self.views = views;
            self.library(|l| l.set_links(ModelRc::new(VecModel::from(self.links()))));
        }
        let empty = page.top.is_none() && page.sections.is_empty();
        let Some(visit) = self.history.last() else { return };
        let welcome = visit.place == Place::Home && empty && self.sources.is_empty() && self.plex.is_none();
        let nothing = if empty && !welcome && !self.sources.is_empty() { "Δεν βρέθηκε τίποτα." } else { "" };
        let problems: Vec<_> = [&self.offline, &self.plex_problem, &problem].into_iter().flatten().map(String::as_str).collect();
        self.status(&if problems.is_empty() { nothing.to_string() } else { problems.join(" · ") });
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
        let web = self.site().is_some();
        let youtube = self.site() == Some(Site::Youtube);
        let is_search = |v: &Visit| matches!(v.place, Place::Search(_));
        let from_search = web && self.history.iter().rev().nth(1).is_some_and(is_search);
        let elsewhere: Vec<Link> = match self.history.last().is_some_and(is_search) {
            true => Site::ALL.map(site_link).into(),
            false => Vec::new(),
        };
        let signed_in = !self.sources.is_empty();
        let (jellyfin, plex) = (self.sources.jellyfin.is_some(), self.plex.is_some());
        let first = self.history.last().is_some_and(|v| v.page.is_none());
        self.library(|l| {
            l.set_page_title(title.into());
            l.set_can_go_back(can_go_back);
            l.set_links(ModelRc::new(VecModel::from(links)));
            l.set_web(web);
            l.set_youtube(youtube);
            if !youtube && l.get_download_stage() == DownloadStage::Choose {
                l.set_download_stage(DownloadStage::None);
            }
            l.set_from_search(from_search);
            l.set_elsewhere(ModelRc::new(VecModel::from(elsewhere)));
            l.set_signed_in(signed_in);
            l.set_jellyfin(jellyfin);
            l.set_plex(plex);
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
            header.image = self.images.want(self.sources.of(&wanted.image.item_id), &wanted).unwrap_or_default();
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
            if let Some(ready) = self.images.want(self.sources.of(&image.image.item_id), &image) {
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

    /// The site that is open, if any.
    fn site(&self) -> Option<Site> {
        match self.history.last()?.place {
            Place::Web(site) => Some(site),
            _ => None,
        }
    }

    /// The page of the site that is open.
    fn web(&self) -> Option<&Web> {
        let site = self.site()?;
        self.webs.iter().find(|w| w.site() == site)
    }

    /// Shows, moves or hides the pages of the sites. Called on every tick.
    pub fn arrange_web(&mut self, video: &slint::Window, controls: &ControlsWindow) {
        let library = Library::get(controls);
        let free = library.get_screen() == Screen::Browse && !Player::get(controls).get_has_file();
        let wanted = self.site().filter(|_| free);
        // First the one that was left, so that the next one gets the keyboard.
        for web in self.webs.iter_mut().filter(|w| Some(w.site()) != wanted && w.is_visible()) {
            if web.is_full() {
                video.set_fullscreen(false);
            }
            self.web_full = false;
            web.arrange(controls.window(), false, false, false);
        }
        let Some(site) = wanted else {
            self.web_in = 6;
            self.web_full = false;
            return;
        };
        if self.webs.iter().any(|w| w.site() == site) {
            self.web_in = 6;
        } else if !self.web_failed {
            if self.web_in > 0 {
                self.web_in -= 1;
                return;
            }
            let url = self.web_url.take().unwrap_or_else(|| site.home().into());
            match Web::new(site, &url, controls.window(), &self.tx) {
                Ok(web) => self.webs.push(web),
                Err(e) => {
                    self.web_failed = true;
                    self.status(&format!("Δεν άνοιξε η σελίδα: {e}"));
                }
            }
        }
        let Some(web) = self.webs.iter_mut().find(|w| w.site() == site) else { return };
        if web.is_full() != self.web_full {
            video.set_fullscreen(self.web_full);
        }
        let stage = library.get_download_stage();
        web.arrange(controls.window(), true, self.web_full, stage != DownloadStage::None);
        if stage == DownloadStage::Choose {
            // The user may go on to another video meanwhile.
            let target = Target::of(&web.url());
            library.set_download_ready(target.is_some());
            library.set_download_list(target.is_some_and(|t| t.has_both()));
        }
    }

    // ---- Saving videos ----

    fn download_stage(&self, stage: DownloadStage) {
        self.library(|l| l.set_download_stage(stage));
    }

    fn download_folder(&self) -> PathBuf {
        match self.settings.downloads.as_str() {
            "" => download::usual_folder(),
            folder => folder.into(),
        }
    }

    fn show_download_folder(&self) {
        let folder = self.download_folder();
        let name = folder.file_name().unwrap_or(folder.as_os_str()).to_string_lossy().into_owned();
        self.library(|l| {
            l.set_download_folder(folder.to_string_lossy().as_ref().into());
            l.set_download_folder_name(name.into());
        });
    }

    fn start_download(&mut self, quality: Quality, whole: bool) {
        let Some(target) = self.web().and_then(|w| Target::of(&w.url())) else { return };
        self.downloads += 1;
        self.downloaded.clear();
        self.download = Some(Job::start(self.downloads, &target, whole, quality, self.download_folder(), &self.tx));
        self.download_update(download::Update::Status("Ξεκινάει…".into(), None));
        self.download_stage(DownloadStage::Running);
    }

    fn download_update(&mut self, update: download::Update) {
        match update {
            download::Update::Status(text, share) => self.library(|l| {
                l.set_download_text(text.into());
                l.set_download_share(share.unwrap_or(0.0));
            }),
            download::Update::File(path) => self.downloaded.push(path),
            download::Update::Done(problem) => {
                self.download = None;
                let saved = match self.downloaded.as_slice() {
                    [] => String::new(),
                    [file] => format!("Κατέβηκε: {}", file.file_name().unwrap_or_default().to_string_lossy()),
                    files => format!("Κατέβηκαν {} αρχεία.", files.len()),
                };
                let text = match problem {
                    Some(problem) if saved.is_empty() => problem,
                    Some(problem) => format!("{saved} Όχι όλα: {problem}"),
                    None if saved.is_empty() => "Δεν βρέθηκε τίποτα για κατέβασμα.".into(),
                    None => saved,
                };
                self.library(|l| {
                    l.set_download_text(text.into());
                    l.set_download_saved(!self.downloaded.is_empty());
                    l.set_download_stage(DownloadStage::Done);
                });
            }
        }
    }

    // ---- Playing ----

    fn play(&mut self, mpv: Option<&Mpv>, item: Item, restart: bool) {
        if let (Some(path), Some(mpv)) = (files::path(&item), mpv) {
            return self.open_file(mpv, path, Vec::new());
        }
        let Some(client) = self.sources.of(&item.id) else { return };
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
            move |tx| match client.previews(&id, &source) {
                Ok(Some(info)) => drop(tx.send(Msg::Trickplay(n, client, info))),
                Ok(None) => {}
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
        let Some(client) = self.sources.of(&item.id) else { return };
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
        self.download = None;
        if let Some(volume) = mpv.and_then(|m| m.get_f64("volume")) {
            self.settings.volume = volume;
        }
        self.settings.save();
        self.webs.clear();
        self.reports = None;
        let _ = self.reports_done.recv_timeout(Duration::from_secs(3));
    }
}

fn site_icon(site: Site) -> LinkIcon {
    match site {
        Site::Youtube => LinkIcon::Youtube,
        Site::Netflix => LinkIcon::Netflix,
        Site::Disney => LinkIcon::Disney,
        Site::Stremio => LinkIcon::Stremio,
    }
}

fn site_link(site: Site) -> Link {
    Link { id: site.id().into(), title: site.title().into(), icon: site_icon(site), ..Default::default() }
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
