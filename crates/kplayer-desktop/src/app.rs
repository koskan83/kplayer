//! Application state. UI callbacks and worker threads only send a `Msg`; everything is
//! applied here, on the UI thread, one message at a time.

use crate::discs;
use crate::download::{self, Job, Quality, Target};
use crate::files::{self, Files};
use crate::folders;
use crate::home;
use crate::images::{self, Images, Picture, Pixels};
use crate::menus;
use crate::overlay;
use crate::pages::{self, Failure, Layout, Page, Place, Section, Top};
use crate::pin::{self, Guard};
use crate::previews::Previews;
use crate::shelf;
use crate::sources::{Client, Sources};
use crate::subsearch::{self, SubSearch};
use crate::store::{self, Settings, clamp_scale};
use crate::live::Live;
use crate::translation::{self, Translation, With};
use crate::tv::{self, Airing, Tv};
use crate::{Ask, Card, CardRow, ControlsWindow, DownloadStage, Header, HeaderKind, Library, Link, LinkIcon, Player, RowKind, Screen};
use crate::update::{self, Updates};
use crate::web::{self, Finder, Site, Web};
use kplayer_jellyfin::{Device, Error, Item, Report, Result, Server, Session, Stream, Trickplay};
use kplayer_mpv::Mpv;
use kplayer_mpv::rescue::{Rescue, State};
use kplayer_plex::{Account, Found, PLEX_TV};
use kplayer_translate::{Cue, Update, model};
use slint::{ComponentHandle, Global, Image, Model, ModelRc, VecModel};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::path::{Path, PathBuf};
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
/// Where the keys of each service are given.
const KEY_PAGES: [(&str, &str); 3] = [
    ("gemini", "https://aistudio.google.com/apikey"),
    ("opensubtitles", "https://www.opensubtitles.com/consumers"),
    ("subdl", "https://subdl.com/panel/api"),
];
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
    /// Whether the user is signed in there.
    WebSigned(Site, bool),
    /// The same, and the results, from a page that a search has opened out of sight.
    FinderSigned(u64, Site, bool),
    Found(u64, Site, Vec<Item>),
    /// An entry of the bar on the left.
    Go(String),
    /// Leaves a library out of the bar, or brings it back.
    ToggleHidden(String),
    /// Shows a site or leaves it out, by its id.
    ToggleSite(String),
    /// The number that opens what is hidden; twice when it is a new one.
    Pin(String, String),
    LeavePin,
    /// Away from a page for signing in.
    LeaveSignIn,
    BeginSignIn,
    /// The order and the filters of the library on screen, as places in their lists.
    Arrange { sort: i32, genre: i32, unwatched: bool },
    FilterChannels(String),
    /// Into the favourite channels, or out of them.
    ToggleStar(String),
    /// To the channel after this one, or before it.
    StepChannel(bool),
    /// From the page with the settings: "gemini", "opensubtitles" or "subdl", and the key; without one it is forgotten.
    KeepKey(String, String),
    KeyPage(String),
    KeepModel(String),
    AddList(String),
    RemoveList(usize),
    /// Typed or chosen; `add` also puts it in the bar.
    OpenFolder { path: String, add: bool },
    /// Puts the folder on screen in the bar, or takes it out.
    PinFolder,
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
    /// A newer version of the program.
    LookForUpdate,
    InstallUpdate,
    /// Not now; it can still be installed from the settings.
    LaterUpdate,
    ToggleUpdates,
    Update(update::Event),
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
    /// Subtitles from the internet or from a file; also from its workers.
    Subs(subsearch::Event),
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
    /// Whether the file whose connection was lost can be read again.
    FileThere(u64, bool),
    Trickplay(u64, Client, Trickplay),
    Sheet(u64, u32, Option<Pixels>),
    /// The original has been read; the file is where the translation will be.
    Translating(u64, Arc<Vec<Cue>>, PathBuf),
    Translated(u64, Update),
    ModelProgress(u32),
    ModelDone(std::result::Result<(), String>),
    Download(u64, download::Update),
    Channels(u64, kplayer_tv::Answer),
}

struct Visit {
    place: Place,
    page: Option<Page>,
    scroll: f32,
    /// Where the keyboard is: the line and the card. None until something was there.
    at: Option<(i32, i32)>,
    /// Of a series: the one that was chosen, if not the one with the next episode.
    season: Option<usize>,
    /// For a search only.
    sites: Asked,
}

/// What a search gets from the sites, each in its own time.
#[derive(Default)]
struct Asked {
    /// Tells it from other searches.
    search: u64,
    /// Those that have not answered yet.
    left: Vec<Site>,
    /// In the order they came, so that nothing on screen moves.
    found: Vec<Section>,
    problems: Vec<String>,
    /// Someone was signed in somewhere.
    answered: bool,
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
    /// It comes over the network.
    distant: bool,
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
    /// The page has been asked for and is not there yet.
    loading: bool,
    /// What is missing from it.
    page_problem: Option<String>,
    /// Why the server that is remembered could not be reached.
    offline: Option<String>,
    /// The libraries of all servers.
    views: Vec<Item>,
    /// The hidden ones can be seen, after the number of the user.
    unlocked: bool,
    guard: Guard,
    /// To hide once there is a number.
    to_hide: Option<String>,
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
    /// Pages out of sight, for the last search.
    finders: Vec<Finder>,
    /// Ticks until the next one is made; each holds up the window for a moment.
    find_in: u8,
    searches: u64,
    updates: Updates,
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
    channel_columns: usize,
    tv: Tv,
    airing: Option<Airing>,
    /// To say once mpv has said what it has to say.
    say: Option<String>,
    settings_problem: String,
    now: Option<NowPlaying>,
    /// Watches over the connection of what is playing.
    rescue: Rescue,
    /// What was last said about it.
    connection: State,
    /// The start for which a worker looks whether the file is there again.
    looking: Option<u64>,
    /// Where a file was last opened again after its connection was lost.
    reopened: Option<f64>,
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
    /// The same for a channel, whose subtitles come as it plays.
    live: Option<Live>,
    /// The number of the subtitles was chosen for a channel, and means nothing for the next video.
    channel_subs: bool,
    translations: u64,
    /// The next episodes are translated too, with the local model or not.
    keep_translating: Option<bool>,
    /// Since when an episode waits for that.
    translate_since: Option<Instant>,
    /// Percentage of the local model that has arrived, and the flag that stops it.
    fetching: Option<(u32, Arc<AtomicBool>)>,
    reports: Option<Sender<ReportJob>>,
    reports_done: Receiver<()>,
    subs: SubSearch,
}

fn small(image: kplayer_jellyfin::ImageRef) -> Picture {
    Picture { image, width: images::SMALL }
}

/// Picture shown for an item: episodes outside their series page use the series poster.
fn picture(item: &Item, layout: Layout) -> Option<Picture> {
    if item.kind == web::PAGE || item.kind == tv::CHANNEL {
        let tag = item.image_tags.as_ref()?.get("Primary")?.clone();
        return Some(small(kplayer_jellyfin::ImageRef { item_id: item.id.clone(), kind: images::WEB, tag }));
    }
    if let Some(path) = files::path(item) {
        return Some(small(kplayer_jellyfin::ImageRef { item_id: item.id.clone(), kind: images::FILE, tag: path.into() }));
    }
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
    if files::path(item).is_some() {
        return picture(item, Layout::Wide).map(|p| Picture { width: images::LARGE, ..p });
    }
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
            let length = (item.duration() > 0.0).then(|| pages::clock(item.duration()));
            let about = length.into_iter().chain(pages::remaining(item)).collect::<Vec<_>>();
            (format!("{number}{}", item.title()), about.join(" · "))
        }
        (_, Layout::Files) => {
            let left = pages::remaining(item).or_else(|| item.overview.clone());
            (item.title().to_string(), left.unwrap_or_default())
        }
        (web::PAGE, _) => (item.title().to_string(), item.overview.clone().unwrap_or_default()),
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
        about: item.overview.as_deref().filter(|_| layout == Layout::Wide).unwrap_or_default().into(),
        image,
        icon: icon(item),
        progress: item.progress() as f32,
        // What was begun again is not done with.
        played: item.played() && item.progress() == 0.0,
        ..Default::default()
    }
}

/// Stands in for a picture that is not there.
fn icon(item: &Item) -> LinkIcon {
    match item.kind.as_str() {
        "Series" | "Season" | "Episode" => LinkIcon::Tv,
        tv::CHANNEL => LinkIcon::Live,
        _ if item.is_playable() || item.kind == web::PAGE || files::path(item).is_some() => LinkIcon::Film,
        _ => LinkIcon::Folder,
    }
}

/// What the id of a card for a season begins with; the rest is its place.
const SEASON: &str = "season:";
/// The entries of the bar that are pages of their own.
const TV: &str = "tv";
const SETTINGS: &str = "settings";
const FILES: &str = "files";

/// The entry of the bar that lists the hidden libraries.
const HIDDEN: &str = "hidden";

/// The bar on the left gets narrow with the window; must match library.slint.
pub fn bar_width(window: f32) -> f32 {
    if window < 900.0 { 68.0 } else { 216.0 }
}

/// How many posters, or channels, of at least this width fit in a line, for a window this wide.
fn columns_for(width: f32, card: f32) -> usize {
    // The bar on the left, 24 px margins, 16 px gaps; must match library-cards.slint, which shares
    // what is left among the cards.
    (((width - bar_width(width) - 48.0 + 16.0) / (card + 16.0)) as usize).max(1)
}
const POSTER: f32 = 160.0;
const CHANNEL: f32 = 184.0;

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
            subs: SubSearch::new(ui.as_weak(), tx.clone()),
            images: Images::new(&tx),
            tx,
            settings: Settings::load(),
            server: None,
            sources: Sources::default(),
            plex: None,
            plex_sign_in: Arc::default(),
            plex_problem: None,
            incomplete: false,
            loading: false,
            page_problem: None,
            offline: None,
            views: Vec::new(),
            unlocked: false,
            guard: Guard::new(),
            to_hide: None,
            files: Files::load(),
            local: None,
            webs: Vec::new(),
            web_url: None,
            web_in: 0,
            web_failed: false,
            web_full: false,
            finders: Vec::new(),
            find_in: 0,
            searches: 0,
            updates: Updates::default(),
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
            channel_columns: 1,
            tv: Tv::default(),
            airing: None,
            say: None,
            settings_problem: String::new(),
            now: None,
            waiting_subs: Vec::new(),
            chapters: Vec::new(),
            next: None,
            next_at: None,
            rescue: Rescue::default(),
            connection: State::Plays,
            looking: None,
            reopened: None,
            starting_next: false,
            previews: None,
            hover: None,
            translation: None,
            live: None,
            channel_subs: false,
            translations: 0,
            keep_translating: None,
            translate_since: None,
            fetching: None,
            reports: Some(reports),
            reports_done,
        };
        app.library(|l| l.set_server_url(app.settings.server.as_str().into()));
        app.show_download_folder();
        if app.settings.updates && update::by_itself() {
            app.updates.look(&app.tx);
        }
        app.show_updates();
        app.plex = app.settings.plex_session();
        let jellyfin = app.settings.session();
        if jellyfin.is_none() && app.plex.is_none() {
            app.visit(Place::Home);
            return app;
        }
        // The rest of the page comes with the servers.
        app.open(Place::Home);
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
                self.visit(Place::Settings);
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
                self.visit(Place::Settings);
            }
            Msg::Go(id) if id == HIDDEN => {
                if self.unlocked { self.lock() } else { self.ask_pin(None) }
            }
            Msg::Pin(pin, again) => self.pin_given(&pin, &again),
            Msg::LeavePin => {
                self.to_hide = None;
                self.library(|l| l.set_screen(Screen::Browse));
                self.settle();
            }
            Msg::Go(id) => self.go(&id),
            Msg::ToggleHidden(id) => self.toggle_hidden(id),
            Msg::ToggleSite(id) => self.toggle_site(&id),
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
            Msg::LeaveSignIn => {
                self.abandon_sign_in();
                self.abandon_plex_code();
                self.library(|l| l.set_screen(Screen::Browse));
                if self.history.is_empty() { self.visit(Place::Home) } else { self.settle() }
            }
            Msg::Arrange { sort, genre, unwatched } => self.arrange(sort, genre, unwatched),
            Msg::FilterChannels(text) => {
                self.tv.filter = text;
                if self.is_at(&Place::Tv) {
                    self.top();
                    self.show();
                    self.settle();
                }
            }
            Msg::ToggleStar(id) => self.toggle_star(&id),
            Msg::StepChannel(forward) => {
                let next = self.airing.as_ref().and_then(|a| self.tv.beside(&a.id, forward));
                if let (Some(id), Some(mpv)) = (next, mpv) {
                    self.play_channel(mpv, &id);
                }
            }
            Msg::Channels(n, answer) if n == self.tv.asked => {
                self.tv.take(answer);
                if matches!(self.history.last(), Some(Visit { place: Place::Tv | Place::Home | Place::Search(_), .. })) {
                    self.keep_scroll();
                    self.show();
                    self.settle();
                }
            }
            Msg::KeepKey(id, key) => self.keep_key(&id, key.trim()),
            Msg::KeyPage(id) => {
                if let Some((_, page)) = KEY_PAGES.iter().find(|(k, _)| *k == id) {
                    web::open_outside(page);
                }
            }
            Msg::KeepModel(name) => {
                self.settings.gemini_model = store::model_name(&name);
                self.settings.save();
                self.show_settings();
            }
            Msg::AddList(list) => {
                let list = list.trim().trim_matches('"').to_string();
                let known = self.settings.tv_lists.contains(&list);
                self.settings_problem = match list.as_str() {
                    "" => String::new(),
                    l if l.starts_with("http://") || l.starts_with("https://") || Path::new(l).is_file() => String::new(),
                    _ => "Η λίστα πρέπει να είναι διεύθυνση που αρχίζει με http ή αρχείο που υπάρχει.".into(),
                };
                if self.settings_problem.is_empty() && !list.is_empty() && !known {
                    self.settings.tv_lists.push(list);
                    self.lists_changed();
                }
                self.show_settings();
            }
            Msg::RemoveList(n) if n < self.settings.tv_lists.len() => {
                self.settings.tv_lists.remove(n);
                self.lists_changed();
                self.show_settings();
            }
            Msg::OpenFolder { path, add } => self.open_folder(&path, add, mpv),
            Msg::PinFolder => self.pin_folder(),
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
                self.ask_sites();
            }
            Msg::SearchSite(id) => {
                let Some(Visit { place: Place::Search(term), .. }) = self.history.last() else { return };
                let Some(site) = Site::ALL.into_iter().find(|s| s.id() == id) else { return };
                let url = site.search(term);
                self.open_site(site, &url);
            }
            Msg::WebSigned(site, signed_in) => self.note_site(site, signed_in),
            Msg::FinderSigned(n, site, signed_in) if n == self.searches => {
                self.note_site(site, signed_in);
                match self.finders.iter_mut().find(|f| f.site() == site) {
                    Some(finder) if signed_in => finder.signed_in(),
                    // The user does not use this one; nothing is missing.
                    Some(_) => self.site_answered(site, None),
                    None => {}
                }
            }
            Msg::Found(n, site, items) if n == self.searches => self.site_answered(site, Some(Ok(items))),
            Msg::Back if self.history.len() > 1 => {
                self.history.pop();
                self.show();
                self.library(|l| l.set_page(l.get_page() + 1));
                self.reload();
            }
            Msg::Refresh if self.site().is_some() => {
                self.web_failed = false;
                self.status("");
                if let Some(web) = self.web() {
                    web.reload();
                }
            }
            Msg::Refresh if self.is_at(&Place::Tv) => {
                self.ask_channels(true);
                self.settle();
            }
            Msg::Refresh if self.is_among_folders() => self.reload(),
            Msg::Refresh => {
                // Sites that did not answer get another chance.
                if self.history.last().is_some_and(|v| !v.sites.problems.is_empty()) {
                    self.keep_scroll();
                    self.ask_sites();
                    self.show();
                }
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
            Msg::Open(id) if id.starts_with(SEASON) => {
                self.keep_scroll();
                if let Some(visit) = self.history.last_mut() {
                    visit.season = id[SEASON.len()..].parse().ok();
                }
                self.show();
            }
            Msg::Open(id) if id.starts_with(tv::ID) => {
                let Some(mpv) = mpv else { return self.status("Το mpv δεν είναι διαθέσιμο.") };
                self.tv.order = tv::order(&self.sections());
                self.play_channel(mpv, &id);
            }
            Msg::Open(id) => {
                let Some(item) = self.items.get(&id).cloned() else { return };
                if let Some((site, url)) = Site::of(&item) {
                    return self.open_site(site, url);
                }
                match item.kind.as_str() {
                    "Movie" | "Series" => self.visit(Place::Title(item)),
                    _ if item.is_playable() || files::path(&item).is_some() => self.play(mpv, item, false),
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
                match picture {
                    Some(picture) => self.put_picture(&image, picture),
                    None => self.miss_picture(&image),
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
            Msg::FileThere(n, there) => {
                if self.looking == Some(n) {
                    self.looking = None;
                }
                if let Some(mpv) = mpv.filter(|m| there && n == self.start && self.connection == State::Lost && m.get_bool("eof-reached") == Some(true)) {
                    self.reopen(mpv);
                }
            }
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
                } else if let (Some(live), Some(mpv)) = (self.live.take(), mpv) {
                    live.end(mpv);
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
                self.show_settings();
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
            Msg::LookForUpdate => {
                self.updates.look(&self.tx);
                self.show_updates();
            }
            Msg::Update(event) => {
                let ready = matches!(event, update::Event::Ready(..));
                self.updates.note(event);
                self.show_updates();
                if ready {
                    self.library(|l| l.set_update_offered(true));
                }
            }
            Msg::InstallUpdate => {
                if self.updates.install() {
                    let _ = slint::quit_event_loop();
                }
                self.show_updates();
            }
            Msg::LaterUpdate => self.library(|l| l.set_update_offered(false)),
            Msg::ToggleUpdates => {
                self.settings.updates = !self.settings.updates;
                self.settings.save();
                self.show_updates();
            }
            Msg::Stop => {
                // Also forgets a video that is still being looked up.
                self.start += 1;
                if let Some(mpv) = mpv {
                    self.finish(mpv);
                }
            }
            Msg::Subs(event) => self.subs.handle(event, mpv),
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
            None if id == TV => Place::Tv,
            None if id == SETTINGS => Place::Settings,
            None if id == FILES => Place::Files,
            None => self.libraries().into_iter().find(|v| v.id == id).map_or(Place::Home, Place::Folder),
        };
        if place == Place::Home {
            self.history.clear();
        } else {
            self.keep_scroll();
            self.history.truncate(1);
        }
        self.visit(place);
    }

    /// Takes what is hidden off the screen again.
    fn lock(&mut self) {
        self.unlocked = false;
        self.finders.clear();
        self.go("home");
    }

    /// `hide`: what to hide after a number has been chosen.
    fn ask_pin(&mut self, hide: Option<String>) {
        self.abandon_sign_in();
        self.abandon_plex_code();
        self.to_hide = hide;
        let new = self.settings.pin.is_empty();
        self.library(|l| {
            l.set_pin_new(new);
            l.set_screen(Screen::Pin);
        });
        self.status("");
    }

    fn pin_given(&mut self, pin: &str, again: &str) {
        if self.settings.pin.is_empty() {
            if !pin::is_good(pin) {
                return self.status("Το PIN έχει από 4 μέχρι 12 ψηφία.");
            }
            if pin != again {
                return self.status("Τα δύο PIN δεν είναι ίδια.");
            }
            let Some(sealed) = pin::seal(pin) else { return self.status("Το PIN δεν αποθηκεύτηκε.") };
            self.settings.pin = sealed;
        } else {
            if let Some(seconds) = self.guard.wait(self.settings.pin_tries) {
                return self.status(&format!("Πολλές λάθος προσπάθειες. Δοκίμασε ξανά σε {seconds} δευτερόλεπτα."));
            }
            if !pin::opens(pin, &self.settings.pin) {
                self.guard.fail();
                self.settings.pin_tries += 1;
                self.settings.save();
                return self.status("Λάθος PIN.");
            }
        }
        self.settings.pin_tries = 0;
        self.settings.save();
        self.library(|l| l.set_screen(Screen::Browse));
        self.status("");
        match self.to_hide.take() {
            Some(id) => self.toggle_hidden(id),
            None => {
                self.unlocked = true;
                self.show();
                self.reload();
            }
        }
    }

    fn toggle_hidden(&mut self, id: String) {
        if self.settings.pin.is_empty() {
            return self.ask_pin(Some(id));
        }
        let hide = !self.settings.hidden.remove(&id);
        if hide {
            self.settings.hidden.insert(id.clone());
        }
        // With nothing left to protect, what is hidden next should go away at once.
        self.unlocked &= !self.settings.hidden.is_empty();
        self.settings.save();
        self.library(|l| l.set_links(ModelRc::new(VecModel::from(self.links()))));
        let inside = self.history.iter().any(|v| matches!(&v.place, Place::Folder(item) if item.id == id));
        if hide && inside {
            self.go("home");
        } else if self.is_at(&Place::Home) || self.is_among_folders() {
            self.reload();
        }
        self.show_settings();
    }

    fn toggle_site(&mut self, id: &str) {
        let Some(site) = Site::ALL.into_iter().find(|s| s.id() == id) else { return };
        if !self.settings.sites_off.remove(id) {
            self.settings.sites_off.insert(id.into());
            // Its page would stay open behind the others.
            self.webs.retain(|w| w.site() != site);
        }
        self.settings.save();
        self.library(|l| l.set_links(ModelRc::new(VecModel::from(self.links()))));
        self.show_settings();
    }

    /// Those of the servers, after the folders that the user has added.
    fn libraries(&self) -> Vec<Item> {
        self.settings.folders.iter().map(|f| folders::item(f)).chain(self.views.iter().cloned()).collect()
    }

    fn links(&self) -> Vec<Link> {
        let libraries = self.libraries();
        let place = |v: &Visit| match &v.place {
            Place::Home => Some("home".to_string()),
            Place::Folder(item) if libraries.iter().any(|v| v.id == item.id) => Some(item.id.clone()),
            Place::Web(site) => Some(site.id().into()),
            Place::Tv => Some(TV.into()),
            Place::Files => Some(FILES.into()),
            Place::Settings => Some(SETTINGS.into()),
            _ => None,
        };
        let current = self.history.iter().rev().find_map(place).unwrap_or_default();
        let link = |id: &str, title: &str, icon| {
            Link { id: id.into(), title: title.into(), icon, current: id == current, ..Default::default() }
        };
        // The name of each server stands above its libraries.
        let mut last = String::new();
        let mut links = vec![link("home", "Αρχική", LinkIcon::Home), link(TV, "Τηλεόραση", LinkIcon::Live), link(FILES, "Φάκελοι", LinkIcon::Folder)];
        let library = |v: &Item| {
            let icon = match v.collection_type.as_deref() {
                Some("movies") => LinkIcon::Film,
                Some("tvshows") => LinkIcon::Tv,
                _ => LinkIcon::Folder,
            };
            let mut link = link(&v.id, v.title(), icon);
            link.inside = true;
            link
        };
        let (hidden, seen): (Vec<_>, Vec<_>) = libraries.iter().partition(|v| self.settings.hidden.contains(&v.id));
        links.extend(seen.into_iter().map(|v| {
            let mut link = library(v);
            let from = self.sources.of(&v.id).map(|c| c.label()).unwrap_or_default();
            if from != last {
                link.heading = from.as_str().into();
                link.heading_icon = if v.id.starts_with(kplayer_plex::ID) { LinkIcon::Plex } else { LinkIcon::Server };
                last = from;
            }
            link
        }));
        if !hidden.is_empty() {
            let title = if self.unlocked { "Κλείδωμα κρυμμένων".to_string() } else { format!("Κρυμμένοι φάκελοι ({})", hidden.len()) };
            links.push(link(HIDDEN, &title, LinkIcon::Hidden));
        }
        if self.unlocked {
            links.extend(hidden.into_iter().map(|v| Link { hidden: true, ..library(v) }));
        }
        links.extend(self.settings.shown_sites().into_iter().enumerate().map(|(n, site)| {
            let mut link = link(site.id(), site.title(), site_icon(site));
            // Otherwise they would seem to belong to the last server.
            if !libraries.is_empty() && n == 0 {
                link.heading = "Σελίδες".into();
                link.heading_icon = LinkIcon::None;
            }
            link
        }));
        links
    }

    /// Notes how far the page is scrolled, before something else is drawn.
    fn keep_scroll(&mut self) {
        if let (Some(ui), Some(visit)) = (self.ui.upgrade(), self.history.last_mut()) {
            let library = Library::get(&ui);
            visit.scroll = library.get_scroll();
            visit.at = Some((library.get_at_row(), library.get_at_column()));
        }
    }

    fn visit(&mut self, place: Place) {
        self.open(place);
        self.reload();
    }

    /// Shows what is known of a page without asking for it.
    fn open(&mut self, place: Place) {
        self.keep_scroll();
        self.web_url = None;
        self.settings_problem.clear();
        self.history.push(Visit { place, page: None, scroll: 0.0, at: None, season: None, sites: Asked::default() });
        self.show();
        self.library(|l| l.set_page(l.get_page() + 1));
    }

    fn reload(&mut self) {
        let Some(visit) = self.history.last() else { return };
        self.load += 1;
        self.page_problem = None;
        self.loading = !matches!(visit.place, Place::Web(_) | Place::Tv | Place::Settings);
        let mine = !self.settings.tv_favourites.is_empty() || !self.settings.tv_last.is_empty();
        let wants_channels = matches!(visit.place, Place::Tv | Place::Search(_)) || (visit.place == Place::Home && mine);
        if !self.loading && !wants_channels {
            return self.status("");
        }
        let (n, place) = (self.load, visit.place.clone());
        if wants_channels && !self.tv.loaded && !self.tv.loading {
            self.ask_channels(false);
        }
        if place == Place::Tv {
            return self.settle();
        }
        let hidden = if self.unlocked { Default::default() } else { self.settings.hidden.clone() };
        let begun = if place == Place::Home { self.files.begun(home::BEGUN) } else { Vec::new() };
        let sources = Sources { hidden, folders: self.settings.folders.clone(), begun, ..self.sources.clone() };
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

    fn open_site(&mut self, site: Site, url: &str) {
        self.visit(Place::Web(site));
        match self.web() {
            Some(web) => web.open(url),
            None => self.web_url = Some(url.into()),
        }
    }

    fn note_site(&mut self, site: Site, signed_in: bool) {
        if self.settings.sites.insert(site.id().into(), signed_in) != Some(signed_in) {
            self.settings.save();
        }
    }

    /// Has the search on screen go on to the sites, except where the user is not signed in.
    fn ask_sites(&mut self) {
        self.finders.clear();
        self.searches += 1;
        let left = self.settings.shown_sites().into_iter().filter(|s| s.is_open() || self.settings.sites.get(s.id()) != Some(&false)).collect();
        if let Some(visit) = self.history.last_mut() {
            visit.sites = Asked { search: self.searches, left, ..Default::default() };
        }
        self.settle();
    }

    /// Opens the pages for a search one after the other, and gives up on those that are late.
    fn tend_finders(&mut self, window: &slint::Window, free: bool) {
        let n = self.searches;
        let asked = self.history.iter().find(|v| n > 0 && v.sites.search == n);
        let Some(Visit { place: Place::Search(term), sites, .. }) = asked else {
            self.finders.clear();
            return;
        };
        let next = sites.left.iter().copied().find(|s| self.finders.iter().all(|f| f.site() != *s));
        if let Some(late) = self.finders.iter().find(|f| f.is_late()).map(Finder::site) {
            return self.site_answered(late, Some(Err("δεν ήρθαν αποτελέσματα".into())));
        }
        let Some(site) = next.filter(|_| free) else {
            self.find_in = 6;
            return;
        };
        if self.find_in > 0 {
            self.find_in -= 1;
            return;
        }
        self.find_in = 6;
        let known = self.settings.sites.get(site.id()) == Some(&true);
        match Finder::new(site, term, known, n, window, &self.tx) {
            Ok(finder) => self.finders.push(finder),
            Err(e) => self.site_answered(site, Some(Err(e.to_string()))),
        }
    }

    /// None when the user is not signed in there.
    fn site_answered(&mut self, site: Site, answer: Option<std::result::Result<Vec<Item>, String>>) {
        self.finders.retain(|f| f.site() != site);
        let n = self.searches;
        let known = self.settings.sites.get(site.id()) == Some(&true);
        let Some(at) = self.history.iter().position(|v| v.sites.search == n && v.sites.left.contains(&site)) else { return };
        let shown = at + 1 == self.history.len();
        let asked = &mut self.history[at].sites;
        asked.left.retain(|s| *s != site);
        match answer {
            Some(Ok(items)) => {
                asked.answered = true;
                if !items.is_empty() {
                    let section = pages::found(site, items);
                    asked.found.push(section.clone());
                    if shown {
                        // Added below what is there, which stays as the user has it.
                        let rows = self.rows_of(&section);
                        self.library(|l| {
                            let all = l.get_rows();
                            if let Some(all) = all.as_any().downcast_ref::<VecModel<CardRow>>() {
                                all.extend(rows);
                            }
                        });
                    }
                }
            }
            Some(Err(problem)) if known => {
                asked.answered = true;
                asked.problems.push(format!("{}: {problem}", site.title()));
            }
            _ => {}
        }
        if shown {
            self.settle();
        }
    }

    /// Says what is missing from the page, or that more is on the way.
    fn settle(&self) {
        let Some(visit) = self.history.last() else { return };
        let tv = visit.place == Place::Tv;
        let local = self.is_among_folders();
        let missing = [&self.offline, &self.plex_problem, &self.page_problem].into_iter().flatten();
        // Folders and channels have nothing to do with the servers.
        let missing = missing.filter(|m| !tv && (!local || Some(*m) == self.page_problem.as_ref()));
        let channels = self.tv.problems.iter().filter(|_| tv);
        let problems: Vec<_> = missing.chain(&visit.sites.problems).chain(channels).map(String::as_str).collect();
        let empty = visit.page.as_ref().is_none_or(|p| p.top.is_none() && p.sections.is_empty()) && visit.sites.found.is_empty();
        let channels = matches!(&visit.place, Place::Search(term) if !self.tv.matching(term).is_empty());
        let waiting = self.loading || !visit.sites.left.is_empty() || (tv && self.tv.loading);
        let own = tv || matches!(visit.place, Place::Home | Place::Settings);
        let nothing = empty && !channels && !waiting && !own && (!self.sources.is_empty() || visit.sites.answered);
        self.status(&match problems.is_empty() {
            true if local && empty && !waiting => "Δεν υπάρχουν βίντεο ή φάκελοι εδώ.".to_string(),
            true if nothing => "Δεν βρέθηκε τίποτα.".to_string(),
            _ => problems.join(" · "),
        });
        self.library(|l| l.set_busy(waiting));
    }

    fn loaded(&mut self, result: std::result::Result<Page, Failure>) {
        let mut page = match result {
            Ok(page) => page,
            Err(e @ Failure { jellyfin: true, error: Error::Unauthorized }) => return self.failed(e),
            Err(e) => {
                self.loading = false;
                self.incomplete = true;
                self.page_problem = Some(format!("Κάτι πήγε στραβά: {}", e.error));
                return self.settle();
            }
        };
        self.loading = false;
        self.page_problem = page.problem.take();
        self.incomplete = self.page_problem.is_some();
        if let Some(views) = page.views.take() {
            self.views = views;
            self.library(|l| l.set_links(ModelRc::new(VecModel::from(self.links()))));
        }
        for section in &mut page.sections {
            self.files.mark(&mut section.items);
        }
        if self.history.last().is_some_and(|v| v.page.as_ref() != Some(&page)) {
            // Keep the place in the list when refreshing what is already shown.
            if self.history.last().is_some_and(|v| v.page.is_some()) {
                self.keep_scroll();
            }
            if let Some(visit) = self.history.last_mut() {
                // Something new on top is not left above the edge, unless the user has gone elsewhere.
                let had_top = visit.page.as_ref().is_some_and(|p| p.top.is_some());
                if page.top.is_some() && !had_top && visit.scroll == 0.0 && visit.at == Some((0, 0)) {
                    visit.at = None;
                }
                visit.page = Some(page);
            }
            self.show();
        }
        self.settle();
    }

    /// Nothing to offer on the home page yet: neither a server nor anything that was watched.
    fn is_new(&self) -> bool {
        let watched = !self.files.is_empty() || !self.settings.tv_favourites.is_empty() || !self.settings.tv_last.is_empty();
        !watched && !self.has_server()
    }

    /// One is there, or is remembered.
    fn has_server(&self) -> bool {
        !self.sources.is_empty() || self.plex.is_some() || self.settings.session().is_some()
    }

    /// The buttons of the home page that lead to everything else.
    fn shortcut_row(&mut self) -> CardRow {
        let cards = Rc::new(VecModel::from(home::shortcuts(self.has_server(), &self.settings.shown_sites())));
        self.cards.push(cards.clone());
        CardRow { kind: RowKind::Shortcuts, cards: cards.into(), ..Default::default() }
    }

    /// The lines of cards of a section, to go below those already made.
    fn rows_of(&mut self, section: &Section) -> Vec<CardRow> {
        let per_row = match section.layout {
            Layout::Grid => self.columns,
            Layout::Channels | Layout::Files => self.channel_columns,
            // The episodes of a season stand one below the other.
            Layout::Wide => 1,
            _ => section.items.len().max(1),
        };
        let mut heading = section.title.as_str();
        let mut rows = Vec::new();
        for chunk in section.items.chunks(per_row) {
            let row = self.cards.len();
            let cards: Vec<Card> = chunk
                .iter()
                .enumerate()
                .map(|(column, item)| {
                    let image = picture(item, section.layout);
                    let ready = image.as_ref().and_then(|i| self.images.peek(i)).unwrap_or_default();
                    let missing = image.as_ref().is_none_or(|i| self.images.has_failed(i));
                    if let Some(image) = image {
                        self.slots.entry(image).or_default().push(Slot::Card(row, column));
                    }
                    self.items.insert(item.id.clone(), item.clone());
                    let mut card = Card { missing, ..card(item, section.layout, ready) };
                    card.played &= section.title != pages::RESUME;
                    self.mark_channel(item, &mut card);
                    card
                })
                .collect();
            let cards = Rc::new(VecModel::from(cards));
            self.cards.push(cards.clone());
            rows.push(CardRow {
                // Only over the first line of a grid.
                title: std::mem::take(&mut heading).into(),
                cards: cards.into(),
                kind: match section.layout {
                    Layout::Posters => RowKind::Posters,
                    Layout::Grid => RowKind::Grid,
                    Layout::Channels => RowKind::Channels,
                    Layout::Files => RowKind::Files,
                    Layout::Wide => RowKind::Episode,
                    Layout::Stills => RowKind::Wide,
                },
            });
        }
        rows
    }

    /// Draws the page on top of the history.
    fn show(&mut self) {
        self.items.clear();
        self.slots.clear();
        self.cards.clear();
        let mut rows = Vec::new();
        let mut header = Header::default();
        let (mut title, mut scroll, mut at) = (String::new(), 0.0, None);
        let top = self.history.last().and_then(|v| {
            title = v.place.title();
            (scroll, at) = (v.scroll, v.at);
            v.page.as_ref()?.top.clone()
        });

        if let Some(top) = &top {
            header = self.header(top);
            // It is there already, larger.
            if matches!(top, Top::Title(..)) {
                title.clear();
            }
        }
        let at_home = self.is_at(&Place::Home);
        let welcome = at_home && self.is_new();
        if at_home && !welcome {
            title = home::greeting();
            rows.push(self.shortcut_row());
        }
        let seasons = self.seasons();
        if let Some(row) = seasons.as_ref().and_then(|(names, chosen)| self.season_row(names, *chosen)) {
            rows.push(row);
        }
        let mut sections = self.sections();
        if let Some((_, chosen)) = seasons {
            // Its name is on the button above.
            sections = sections.into_iter().skip(chosen).take(1).map(|s| Section { title: String::new(), ..s }).collect();
        }
        if let Some(Top::Hero { item, .. }) = &top {
            without_first(&mut sections, &item.id);
        }
        for section in &sections {
            rows.extend(self.rows_of(section));
        }
        let first_row = if top.is_some() { -1 } else { 0 };
        let (row, column) = at.unwrap_or((first_row, 0));
        let row = row.clamp(first_row, (rows.len() as i32 - 1).max(first_row));
        let last = usize::try_from(row).ok().and_then(|r| self.cards.get(r)).map_or(i32::MAX, |c| (c.row_count() as i32 - 1).max(0));
        let services: Vec<_> = self.settings.shown_sites().into_iter().map(site_link).collect();
        // The tiles of the first page: three ways to begin, the television and the sites.
        let last = if welcome { 3 + services.len() as i32 } else { last };
        let shown = sections.iter().map(|s| s.items.len()).sum();
        self.show_shelf(shown);
        let can_go_back = self.history.len() > 1;
        let links = self.links();
        let web = self.site().is_some();
        let youtube = self.site() == Some(Site::Youtube);
        let is_search = |v: &Visit| matches!(v.place, Place::Search(_));
        let from_search = web && self.history.iter().rev().nth(1).is_some_and(is_search);
        let elsewhere: Vec<Link> = match self.history.last().is_some_and(is_search) {
            true => self.settings.shown_sites().into_iter().map(site_link).collect(),
            false => Vec::new(),
        };
        let signed_in = !self.sources.is_empty();
        let (jellyfin, plex) = (self.sources.jellyfin.is_some(), self.plex.is_some());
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
            l.set_welcome(welcome);
            l.set_services(ModelRc::new(VecModel::from(services)));
            l.set_header(header);
            l.set_rows(ModelRc::new(VecModel::from(rows)));
            l.set_scroll(scroll);
            l.set_at_row(row);
            l.set_at_column(column.min(last));
        });
        self.show_settings();
    }

    fn header(&mut self, top: &Top) -> Header {
        let mut header = match top {
            Top::Title(item, play) => {
                let year = item.production_year.map(|y| y.to_string());
                let length = (item.kind != "Series" && item.duration() > 0.0).then(|| pages::clock(item.duration()));
                Header {
                    kind: HeaderKind::Title,
                    icon: icon(item),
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
            header.missing = self.images.has_failed(&wanted);
            header.image = self.images.want(self.sources.of(&wanted.image.item_id), &wanted).unwrap_or_default();
            self.slots.entry(wanted).or_default().push(Slot::Header);
        } else {
            header.missing = true;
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
                            card.missing = false;
                            cards.set_row_data(*column, card);
                        }
                    }
                }
            }
        }
    }

    /// Re-wraps grids when the window gets wider or narrower.
    pub fn set_width(&mut self, width: f32) {
        let (columns, channels) = (columns_for(width, POSTER), columns_for(width, CHANNEL));
        if (columns, channels) != (self.columns, self.channel_columns) {
            (self.columns, self.channel_columns) = (columns, channels);
            self.library(|l| {
                l.set_columns(columns as i32);
                l.set_channel_columns(channels as i32);
            });
            if !self.history.is_empty() {
                self.keep_scroll();
                self.show();
            }
        }
    }

    // ---- What a page shows ----

    fn is_at(&self, place: &Place) -> bool {
        self.history.last().is_some_and(|v| v.place == *place)
    }

    /// Back to the beginning of the page, for when something else is on it.
    fn top(&mut self) {
        if let Some(visit) = self.history.last_mut() {
            (visit.scroll, visit.at) = (0.0, None);
        }
    }

    /// The lines of the page on screen, as the user wants them.
    fn sections(&self) -> Vec<Section> {
        let Some(visit) = self.history.last() else { return Vec::new() };
        let mut sections = visit.page.as_ref().map(|p| p.sections.clone()).unwrap_or_default();
        match &visit.place {
            Place::Tv => return self.tv.sections(&self.settings.tv_favourites, &self.settings.tv_last, self.channel_columns),
            Place::Home => {
                let items = self.tv.mine(&self.settings.tv_favourites, &self.settings.tv_last, self.channel_columns);
                if !items.is_empty() {
                    // Above what is new.
                    let at = sections.iter().position(|s| s.title.starts_with(pages::NEWS)).unwrap_or(sections.len());
                    sections.insert(at, Section { title: "Τα κανάλια σου".into(), layout: Layout::Channels, items });
                }
            }
            Place::Folder(parent) => {
                if let Some(shelf) = self.settings.shelves.get(&parent.id) {
                    sections.iter_mut().for_each(|s| s.items = shelf::arranged(&s.items, shelf));
                    sections.retain(|s| !s.items.is_empty());
                }
            }
            Place::Search(term) => {
                let items = self.tv.matching(term);
                if !items.is_empty() {
                    sections.push(Section { title: "Τηλεόραση".into(), layout: Layout::Channels, items });
                }
            }
            _ => {}
        }
        // The sites come last, as their results are added below what is there.
        sections.extend(visit.sites.found.iter().cloned());
        sections
    }

    /// The names of the seasons, when a series is on screen, and the one to show.
    fn seasons(&self) -> Option<(Vec<String>, usize)> {
        let visit = self.history.last()?;
        let page = visit.page.as_ref()?;
        let Some(Top::Title(series, play)) = &page.top else { return None };
        if series.kind != "Series" || page.sections.is_empty() {
            return None;
        }
        let next = play.as_ref().and_then(|p| page.sections.iter().position(|s| s.items.iter().any(|e| e.id == p.item.id)));
        let chosen = visit.season.or(next).unwrap_or(0).min(page.sections.len() - 1);
        Some((page.sections.iter().map(|s| s.title.clone()).collect(), chosen))
    }

    fn season_row(&mut self, names: &[String], chosen: usize) -> Option<CardRow> {
        let card = |(n, name): (usize, &String)| Card {
            id: format!("{SEASON}{n}").into(),
            title: name.as_str().into(),
            played: n == chosen,
            ..Default::default()
        };
        let cards = Rc::new(VecModel::from(names.iter().enumerate().map(card).collect::<Vec<_>>()));
        self.cards.push(cards.clone());
        Some(CardRow { kind: RowKind::Seasons, cards: cards.into(), ..Default::default() })
    }

    /// The library on screen with everything that it has.
    fn shelf_items(&self) -> Option<(&str, Vec<Item>)> {
        let visit = self.history.last()?;
        let Place::Folder(parent) = &visit.place else { return None };
        let sections = &visit.page.as_ref()?.sections;
        // An empty folder can still be taken out of the bar.
        if sections.is_empty() && folders::path(parent).is_none() {
            return None;
        }
        Some((parent.id.as_str(), sections.iter().flat_map(|s| s.items.iter().cloned()).collect()))
    }

    /// The line above a library or above the channels. `shown`: how many cards there are.
    fn show_shelf(&self, shown: usize) {
        let (tv, mut count, mut empty) = (self.is_at(&Place::Tv), String::new(), "");
        let names = |all: Vec<slint::SharedString>| ModelRc::new(VecModel::from(all));
        let mut sortable = false;
        let folder = self.folder().map(str::to_string);
        let pinned = folder.as_ref().is_some_and(|f| self.settings.folders.iter().any(|p| folders::same(p, f)));
        let choosing = self.is_at(&Place::Files);
        if let Some((id, items)) = self.shelf_items() {
            let shelf = self.settings.shelves.get(id).cloned().unwrap_or_default();
            let (sorts, genres) = (shelf::sorts(&items), shelf::genres(&items));
            let sort = sorts.iter().position(|s| *s == shelf.sort).unwrap_or(0) as i32;
            let genre = genres.iter().position(|g| *g == shelf.genre).map_or(0, |n| n as i32 + 1);
            sortable = true;
            count = match (shown, items.len()) {
                (1, 1) => "1 τίτλος".into(),
                (n, all) if n == all => format!("{n} τίτλοι"),
                (n, all) => format!("{n} από {all}"),
            };
            if folders::path_of(id).is_some() {
                count = match items.iter().filter(|i| files::path(i).is_some()).count() {
                    0 => String::new(),
                    n => format!("{n} βίντεο"),
                };
            } else if shown == 0 {
                empty = "Τίποτα δεν ταιριάζει με αυτά τα φίλτρα.";
            }
            self.library(|l| {
                l.set_sorts(names(sorts.iter().map(|s| s.title().into()).collect()));
                l.set_sort(sort);
                l.set_genres(names([slint::SharedString::from("Όλα τα είδη")].into_iter().chain(genres.iter().map(Into::into)).collect()));
                l.set_genre(genre);
                l.set_unwatched(shelf.unwatched);
            });
        }
        if tv {
            let all = self.tv.len();
            count = if self.tv.filter.trim().is_empty() { format!("{all} κανάλια") } else { format!("{shown} από {all}") };
            if all == 0 {
                count.clear();
            }
            empty = match shown {
                0 if self.tv.loading => "Φορτώνουν τα κανάλια…",
                0 if all == 0 => "Δεν βρέθηκαν κανάλια. Έλεγξε τη σύνδεση και πάτα «Ανανέωση».",
                0 => "Κανένα κανάλι δεν ταιριάζει.",
                _ => "",
            };
        }
        self.library(|l| {
            l.set_tv(tv);
            l.set_tv_filter(self.tv.filter.as_str().into());
            l.set_sortable(sortable);
            l.set_folder(folder.is_some());
            l.set_folder_pinned(pinned);
            l.set_folders(choosing);
            l.set_count(count.into());
            l.set_empty_text(empty.into());
        });
    }

    fn arrange(&mut self, sort: i32, genre: i32, unwatched: bool) {
        let Some((id, items)) = self.shelf_items() else { return };
        let at = |n: i32| usize::try_from(n).ok();
        let sort = at(sort).and_then(|n| shelf::sorts(&items).get(n).copied()).unwrap_or_default();
        let genre = at(genre - 1).and_then(|n| shelf::genres(&items).get(n).cloned()).unwrap_or_default();
        let (id, shelf) = (id.to_string(), shelf::Shelf { sort, unwatched, genre });
        if self.settings.shelves.get(&id).cloned().unwrap_or_default() == shelf {
            return;
        }
        if shelf == Default::default() {
            self.settings.shelves.remove(&id);
        } else {
            self.settings.shelves.insert(id, shelf);
        }
        self.settings.save();
        self.top();
        self.show();
    }

    fn miss_picture(&self, image: &Picture) {
        for slot in self.slots.get(image).into_iter().flatten() {
            match slot {
                Slot::Header => self.library(|l| l.set_header(Header { missing: true, ..l.get_header() })),
                Slot::Card(row, column) => {
                    if let Some(card) = self.cards[*row].row_data(*column) {
                        self.cards[*row].set_row_data(*column, Card { missing: true, ..card });
                    }
                }
            }
        }
    }

    // ---- Settings ----

    /// Fills in the page with the settings, if that is what is shown.
    fn show_settings(&self) {
        let shown = self.is_at(&Place::Settings);
        self.library(|l| l.set_settings(shown));
        if !shown {
            return;
        }
        let keys = store::subtitle_keys();
        let hidden: Vec<_> = self.links().into_iter().filter(|l| l.hidden).collect();
        let count = self.libraries().iter().filter(|v| self.settings.hidden.contains(&v.id)).count();
        let services = Site::ALL.map(|s| Link { hidden: self.settings.sites_off.contains(s.id()), ..site_link(s) });
        let lists: Vec<slint::SharedString> = self.settings.tv_lists.iter().map(Into::into).collect();
        self.library(|l| {
            l.set_user_name(self.settings.user_name.as_str().into());
            l.set_server_url(self.settings.server.as_str().into());
            l.set_plex_name(self.settings.plex_name.as_str().into());
            l.set_has_gemini(store::gemini_key().is_some());
            l.set_gemini_model(self.settings.gemini_model.as_str().into());
            l.set_has_opensubtitles(!keys.opensubtitles.is_empty());
            l.set_has_subdl(!keys.subdl.is_empty());
            l.set_tv_lists(ModelRc::new(VecModel::from(lists)));
            l.set_hidden_count(count as i32);
            // The same buttons stay, so that the keyboard does not lose its place.
            let there = l.get_all_services();
            if there.row_count() == services.len() {
                services.into_iter().enumerate().for_each(|(n, link)| there.set_row_data(n, link));
            } else {
                l.set_all_services(ModelRc::new(VecModel::from(services.to_vec())));
            }
            l.set_unlocked(self.unlocked);
            l.set_hidden_links(ModelRc::new(VecModel::from(hidden)));
            l.set_settings_problem(self.settings_problem.as_str().into());
        });
    }

    fn show_updates(&self) {
        self.library(|l| {
            l.set_version(update::VERSION.into());
            l.set_update_version(self.updates.version().into());
            l.set_update_text(self.updates.text.as_str().into());
            l.set_update_busy(self.updates.busy);
            l.set_updates_on(self.settings.updates);
        });
    }

    fn keep_key(&mut self, id: &str, key: &str) {
        let kept = match (id, key) {
            ("gemini", "") => {
                store::forget_gemini_key();
                Ok(())
            }
            ("gemini", key) => store::save_gemini_key(key),
            ("opensubtitles" | "subdl", key) => store::save_subtitle_key(id, key),
            _ => return,
        };
        self.settings_problem = kept.err().map(|e| format!("Δεν άλλαξε το κλειδί: {e}")).unwrap_or_default();
        self.show_settings();
    }

    // ---- Folders ----

    /// The folder on screen.
    fn folder(&self) -> Option<&str> {
        match &self.history.last()?.place {
            Place::Folder(item) => folders::path(item),
            _ => None,
        }
    }

    fn is_among_folders(&self) -> bool {
        self.folder().is_some() || self.is_at(&Place::Files)
    }

    fn open_folder(&mut self, path: &str, add: bool, mpv: Option<&Mpv>) {
        let Some(path) = folders::clean(path) else {
            self.page_problem = Some(r"Γράψε όλη τη διαδρομή, π.χ. D:\Ταινίες ή \\nas\video.".into());
            return self.settle();
        };
        if let Some(mpv) = mpv.filter(|_| files::is_video(Path::new(&path)) || discs::is_folder(Path::new(&path))) {
            return self.open_file(mpv, &path, Vec::new());
        }
        // One that is in the bar is known by the name it has there.
        let known = self.settings.folders.iter().find(|f| folders::same(f, &path)).cloned();
        if add && known.is_none() {
            self.settings.folders.push(path.clone());
            self.settings.save();
        }
        self.visit(Place::Folder(folders::item(&known.unwrap_or(path))));
    }

    fn pin_folder(&mut self) {
        let Some(path) = self.folder().map(str::to_string) else { return };
        match self.settings.folders.iter().position(|f| folders::same(f, &path)) {
            Some(n) => drop(self.settings.folders.remove(n)),
            None => self.settings.folders.push(path),
        }
        self.settings.save();
        self.keep_scroll();
        self.show();
    }

    // ---- Television ----

    fn ask_channels(&mut self, refresh: bool) {
        self.tv.asked += 1;
        self.tv.loading = true;
        let (n, lists) = (self.tv.asked, self.settings.tv_lists.clone());
        self.spawn(move |tx| drop(tx.send(Msg::Channels(n, kplayer_tv::channels(&lists, &store::tv_dir(), refresh)))));
    }

    /// They are read when the channels are next looked at.
    fn lists_changed(&mut self) {
        self.settings.save();
        // Also overtakes an answer that is still on its way.
        self.tv.asked += 1;
        (self.tv.loading, self.tv.loaded) = (false, false);
    }

    fn mark_channel(&self, item: &Item, card: &mut Card) {
        let Some(channel) = self.tv.find(&item.id) else { return };
        card.star = self.settings.tv_favourites.contains(&channel.id);
        card.badge = channel.quality.as_str().into();
        card.note = tv::note(channel).into();
        card.subtitle = channel.group.as_str().into();
    }

    fn toggle_star(&mut self, item: &str) {
        let Some(id) = item.strip_prefix(tv::ID) else { return };
        let favourites = &mut self.settings.tv_favourites;
        match favourites.iter().position(|f| f == id) {
            Some(n) => drop(favourites.remove(n)),
            None => favourites.push(id.into()),
        }
        self.settings.save();
        self.keep_scroll();
        let rows = self.cards.len() as i32;
        self.show();
        // The favourites are above the rest, which may have moved; the keyboard stays on its channel.
        let moved = self.cards.len() as i32 - rows;
        self.library(|l| {
            if l.get_at_row() >= 0 {
                l.set_at_row((l.get_at_row() + moved).max(0));
            }
        });
    }

    fn set_live(&self, live: bool) {
        if let Some(ui) = self.ui.upgrade() {
            Player::get(&ui).set_live(live);
        }
    }

    fn play_channel(&mut self, mpv: &Mpv, id: &str) {
        let Some(channel) = self.tv.find(id).cloned() else { return };
        self.finish(mpv);
        self.start += 1;
        self.waiting_subs.clear();
        self.keep_translating = None;
        let _ = mpv.set("http-header-fields", "");
        // Nothing is looked for or brought back for a channel.
        self.subs.play_file(&channel.url);
        self.load_file(mpv, &["loadfile", &tv::address(&channel, false), "replace", "-1", &tv::options(&channel)]);
        self.channel_subs = true;
        let now = Instant::now();
        self.airing = Some(Airing { id: id.into(), since: now, tried: now, started: false, failed: false, again: false });
        self.set_live(true);
    }

    /// Notes a channel once it plays, and gives up on one that does not.
    fn watch_channel(&mut self, mpv: &Mpv) {
        let Some(airing) = &mut self.airing else { return };
        let gone = airing.failed || (mpv.get_bool("idle-active") == Some(true) && airing.tried.elapsed() > Duration::from_secs(1));
        if gone && !airing.started && !airing.again {
            (airing.again, airing.failed, airing.tried) = (true, false, Instant::now());
            if let Some(channel) = self.tv.find(&airing.id) {
                let _ = mpv.command(&["loadfile", &tv::address(channel, true), "replace", "-1", &tv::options(channel)]);
            }
        } else if !airing.started && !gone {
            airing.started = mpv.get_f64("time-pos").is_some();
            if airing.started {
                let id = airing.id[tv::ID.len()..].to_string();
                tv::note_watched(&mut self.settings.tv_last, &id);
                self.settings.save();
                self.keep_scroll();
                self.show();
                self.select_channel();
            } else if airing.since.elapsed() > tv::START_WITHIN {
                self.channel_failed();
                self.finish(mpv);
            }
        } else if gone {
            self.channel_failed();
            self.stopped();
        }
    }

    /// Leaves the keyboard on what is playing, in its group, for when the user comes back.
    fn select_channel(&self) {
        let Some(airing) = &self.airing else { return };
        let place = |cards: &Rc<VecModel<Card>>| cards.iter().position(|c| c.id == airing.id);
        let found = self.cards.iter().enumerate().rev().find_map(|(row, cards)| Some((row, place(cards)?)));
        if let Some((row, column)) = found {
            self.library(|l| {
                l.set_at_row(row as i32);
                l.set_at_column(column as i32);
            });
        }
    }

    /// The user did not stop it: says why it is not there.
    fn channel_failed(&mut self) {
        self.set_live(false);
        let Some(airing) = self.airing.take() else { return };
        self.say = self.tv.find(&airing.id).map(|c| tv::problem(c, airing.started));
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
        self.tend_finders(controls.window(), free);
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
        let Some(distant) = self.local.as_ref().filter(|l| l.started).map(|l| l.distant) else { return };
        if mpv.get_bool("idle-active") == Some(true) {
            return self.stopped();
        }
        let state = match mpv.get_bool("eof-reached") {
            _ if distant => self.watch_connection(mpv),
            Some(true) => State::Ended,
            _ => State::Plays,
        };
        let Some(local) = &mut self.local else { return };
        if state != State::Ended {
            local.position = if distant { self.rescue.position() } else { mpv.get_f64("time-pos").unwrap_or(local.position) };
            self.next_at = None;
            if state == State::Lost {
                self.look_for_file();
            }
            return;
        }
        local.position = local.duration;
        // Otherwise the last picture stays.
        let next = self.next.as_ref().and_then(files::path);
        if next.is_some_and(|n| files::is_sequel(&local.path, n)) {
            self.ended(mpv);
        }
    }

    /// Goes on by itself after the connection was lost, and says so meanwhile.
    fn watch_connection(&mut self, mpv: &Mpv) -> State {
        let state = self.rescue.watch(mpv);
        let before = std::mem::replace(&mut self.connection, state);
        if state != before && (matches!(before, State::Lost | State::GaveUp) || matches!(state, State::Lost | State::GaveUp)) {
            self.message(match state {
                State::Lost => "Χάθηκε η σύνδεση. Το βίντεο συνεχίζει μόλις επιστρέψει…",
                State::GaveUp => "Το βίντεο σταμάτησε πριν το τέλος του: η σύνδεση δεν επέστρεψε, ή το αρχείο δεν είναι ολόκληρο. Πάτα αναπαραγωγή για να ξαναδοκιμάσει.",
                State::Plays | State::Ended => "",
            });
        }
        state
    }

    /// A file of another computer often has to be opened again. Asking for it may take long, so a worker does.
    fn look_for_file(&mut self) {
        let Some(local) = &self.local else { return };
        let (n, path) = (self.start, local.path.clone());
        // When it stops at the same place again, opening it once more does not help.
        let in_vain = self.reopened.is_some_and(|at| (at - local.position).abs() < 5.0);
        if self.looking == Some(n) || self.rescue.tries() < 2 || in_vain || path.contains("://") {
            return;
        }
        self.looking = Some(n);
        self.spawn(move |tx| {
            let there = std::fs::File::open(&path).is_ok();
            if !there {
                std::thread::sleep(Duration::from_secs(2));
            }
            let _ = tx.send(Msg::FileThere(n, there));
        });
    }

    fn reopen(&mut self, mpv: &Mpv) {
        let Some((path, at)) = self.local.as_ref().map(|l| (l.path.clone(), l.position)) else { return };
        let kept = ["aid", "speed"].into_iter().filter_map(|name| Some(format!("{name}={}", mpv.get_string(name)?))).collect();
        self.open_file_at(mpv, &path, Vec::new(), Some(at), kept);
        self.reopened = Some(at);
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
        // Whoever opens the window again may be someone else.
        if self.unlocked && link.is_minimized() {
            self.lock();
        }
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
        self.reopened = None;
        self.open_file_at(mpv, path, subs, None, Vec::new());
    }

    /// From where it was left, unless there is a place to begin. The options are for mpv.
    fn open_file_at(&mut self, mpv: &Mpv, path: &str, subs: Vec<String>, at: Option<f64>, mut options: Vec<String>) {
        self.finish(mpv);
        self.start += 1;
        self.waiting_subs = subs;
        let _ = mpv.set("http-header-fields", "");
        let _ = mpv.set("force-media-title", "");
        let path = files::full(path);
        let from = at.unwrap_or_else(|| self.files.position(&path));
        let distant = folders::is_distant(&path);
        self.subs.play_file(&path);
        options.push(format!("start={from}"));
        if distant {
            options.push("cache=yes".into());
        }
        let mut address = path.clone();
        if let Some(disc) = discs::at(Path::new(&path)) {
            let (opened, (name, value)) = disc.command();
            address = opened;
            options.push(tv::option(name, &value));
            options.push(tv::option("force-media-title", files::item(Path::new(&path)).title()));
        }
        self.load_file(mpv, &["loadfile", &address, "replace", "-1", &options.join(",")]);
        if !Path::new(&path).exists() {
            return;
        }
        let (n, current) = (self.start, path.clone());
        self.spawn(move |tx| {
            if let Some(next) = files::next(&current) {
                let _ = tx.send(Msg::Next(n, Box::new(next)));
            }
        });
        self.local = Some(Local { path, position: from, duration: 0.0, started: false, distant });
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
        if self.airing.is_some() {
            if self.live.as_ref().is_some_and(|l| l.with == with) {
                return;
            }
            self.message("");
            if let Some(live) = self.live.take() {
                live.end(mpv);
            }
            match Live::start(mpv, with) {
                Ok(live) => self.live = Some(live),
                Err(e) => self.message(&e),
            }
            return;
        }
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
            None => match &self.live {
                Some(live) => live.status().into(),
                None => self.translation.as_ref().map(Translation::status).unwrap_or_default(),
            },
        }
    }

    /// Called about ten times a second.
    pub fn watch_translation(&mut self, mpv: &Mpv) {
        if mpv.get_bool("idle-active") == Some(true) {
            self.translation = None;
            self.live = None;
        } else if let Some(translation) = &mut self.translation {
            translation.watch(mpv);
        } else if let Some(live) = &mut self.live {
            if let Err(problem) = live.watch(mpv) {
                self.live = None;
                self.message(&problem);
            }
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

    fn load_file(&mut self, mpv: &Mpv, command: &[&str]) {
        if std::mem::take(&mut self.channel_subs) {
            let _ = mpv.set("sid", "auto");
        }
        self.message("");
        (self.rescue, self.connection) = (Rescue::default(), State::Plays);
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
        self.subs.play_item(item);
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
        self.subs.restore(mpv, !subs.is_empty());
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
        // The next tick decides what to do about a channel.
        if let Some(airing) = &mut self.airing {
            airing.failed = true;
            self.say = Some(String::new());
            return;
        }
        self.stopped();
    }

    fn stopped(&mut self) {
        if self.airing.take().is_some() {
            self.set_live(false);
        }
        if let Some(local) = self.local.take().filter(|l| l.started) {
            self.files.note(&local.path, local.position, local.duration);
            self.files.save();
            // They show how far each video was seen.
            if self.is_among_folders() || self.is_at(&Place::Home) {
                self.reload();
            }
        }
        self.next = None;
        self.next_at = None;
        self.starting_next = false;
        self.previews = None;
        self.translation = None;
        self.live = None;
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
        self.watch_channel(mpv);
        if let Some(text) = self.say.take() {
            self.message(&text);
        }
        // Something from an address, of which nothing is remembered.
        if self.now.is_none() && self.local.is_none() && self.airing.is_none() && mpv.get_bool("idle-active") == Some(false) {
            self.watch_connection(mpv);
        }
        let Some(mut now) = self.now.take() else { return };
        if now.started {
            // Stopped from outside, for example with the keyboard's stop key.
            if mpv.get_bool("idle-active") == Some(true) {
                self.now = Some(now);
                return self.stopped();
            }
            let state = self.watch_connection(mpv);
            now.position = self.rescue.position();
            let paused = mpv.get_bool("pause").unwrap_or(false);
            if state == State::Ended {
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

/// Takes the first card away when the page already begins with the same thing.
fn without_first(sections: &mut Vec<Section>, id: &str) {
    if let Some(section) = sections.first_mut().filter(|s| s.items.first().is_some_and(|i| i.id == id)) {
        section.items.remove(0);
        if section.items.is_empty() {
            sections.remove(0);
        }
    }
}

pub fn site_icon(site: Site) -> LinkIcon {
    match site {
        Site::Youtube => LinkIcon::Youtube,
        Site::Netflix => LinkIcon::Netflix,
        Site::Disney => LinkIcon::Disney,
        Site::Prime => LinkIcon::Prime,
        Site::Ertflix => LinkIcon::Ertflix,
        Site::Stremio => LinkIcon::Stremio,
    }
}

fn site_link(site: Site) -> Link {
    Link { id: site.id().into(), title: site.title().into(), icon: site_icon(site), ..Default::default() }
}

#[cfg(test)]
mod tests {
    use super::{CHANNEL, POSTER, Section, without_first};
    use crate::pages::Layout;
    use kplayer_jellyfin::Item;

    fn columns_for(width: f32) -> usize {
        super::columns_for(width, POSTER)
    }

    #[test]
    fn what_is_on_top_is_not_repeated() {
        let item = |id: &str| Item { id: id.into(), ..Default::default() };
        let section = |ids: &[&str]| Section { title: String::new(), layout: Layout::Stills, items: ids.iter().map(|i| item(i)).collect() };
        let mut sections = vec![section(&["a", "b"]), section(&["a"])];
        without_first(&mut sections, "a");
        assert_eq!(sections, [section(&["b"]), section(&["a"])]);
        without_first(&mut sections, "a");
        assert_eq!(sections.len(), 2);
        without_first(&mut sections, "b");
        assert_eq!(sections, [section(&["a"])]);
    }

    #[test]
    fn fits_posters_to_width() {
        assert_eq!(columns_for(100.0), 1);
        // Two posters need 68 + 24 + 160 + 16 + 160 + 24 = 452.
        assert_eq!(columns_for(451.0), 1);
        assert_eq!(columns_for(452.0), 2);
        // The wide bar: 216 + 24 + 4 * 160 + 3 * 16 + 24 = 952.
        assert_eq!(columns_for(951.0), 3);
        assert_eq!(columns_for(952.0), 4);
        assert_eq!(super::columns_for(952.0, CHANNEL), 3);
    }
}
