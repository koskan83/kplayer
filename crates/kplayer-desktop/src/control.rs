//! Carries out what the keys, the buttons, the mouse and the lists of the player ask for,
//! and says on the video what has changed.

use crate::app::Msg;
use crate::keys::{self, Action};
use crate::menus::{self, Now};
use crate::osd::{self, Clicks, Steps, Wheel};
use crate::pages::clock;
use crate::subsearch::Event;
use crate::{Ask, ControlsWindow, MenuKind, Panel, Player, Shared, VideoWindow, names, store};
use kplayer_mpv::Mpv;
use serde::{Deserialize, Serialize};
use slint::winit_030::{WinitWindowAccessor, winit::window::WindowLevel};
use slint::{ComponentHandle, Global};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

/// The names, and what mpv has to be told: the shape, and whether to fill the screen.
const ASPECTS: [(&str, &str, &str); 5] = [
    ("αυτόματη", "-1", "0"),
    ("16:9", "16:9", "0"),
    ("4:3", "4:3", "0"),
    ("2.35:1", "2.35:1", "0"),
    ("γέμισμα οθόνης", "-1", "1"),
];
/// While the mouse is dragged along the seek bar.
const SCRUB_EVERY: Duration = Duration::from_millis(90);
/// The highest that subtitles can stand, in percent from the top.
const HIGHEST: u32 = 30;

/// Small choices of the player that last.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Prefs {
    /// The last translation was made with the local model.
    translate_local: bool,
    /// The time that is left is shown, not the time that has gone.
    show_left: bool,
    /// Percent from the top.
    sub_place: u32,
}

impl Default for Prefs {
    fn default() -> Self {
        Self { translate_local: false, show_left: false, sub_place: 100 }
    }
}

fn prefs_file() -> Option<PathBuf> {
    Some(store::files_file()?.with_file_name("player.json"))
}

impl Prefs {
    fn load() -> Self {
        let text = prefs_file().and_then(|f| std::fs::read(f).ok()).unwrap_or_default();
        let mut prefs: Self = serde_json::from_slice(&text).unwrap_or_default();
        prefs.sub_place = prefs.sub_place.clamp(HIGHEST, 100);
        prefs
    }

    fn save(&self) {
        let text = serde_json::to_vec_pretty(self).unwrap_or_default();
        if let Some(Err(e)) = prefs_file().map(|f| kplayer_translate::save(&f, &text)) {
            eprintln!("player.json not saved: {e}");
        }
    }
}

#[derive(Default)]
struct State {
    prefs: Prefs,
    osd_until: Option<Instant>,
    steps: Steps,
    clicks: Clicks,
    wheel: Wheel,
    /// Where the mouse has dragged the seek bar, until mpv is told.
    scrub: Option<f64>,
    scrubbed: Option<Instant>,
    aspect: usize,
    on_top: bool,
    info: bool,
    /// Pictures being saved, by the number of their command.
    shots: Vec<(u64, PathBuf)>,
    shot: u64,
}

pub struct Control {
    mpv: Shared,
    tx: Sender<Msg>,
    video: slint::Weak<VideoWindow>,
    controls: slint::Weak<ControlsWindow>,
    state: RefCell<State>,
}

/// Something a file can be called.
fn file_name(title: &str) -> String {
    let good = |c: char| if c.is_control() || r#"<>:"/\|?*"#.contains(c) { ' ' } else { c };
    let name: String = title.chars().map(good).take(100).collect();
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let name = name.trim_end_matches('.');
    if name.is_empty() { "kplayer".into() } else { name.into() }
}

/// A file that is not there yet.
fn free_file(folder: &Path, name: &str) -> PathBuf {
    let numbered = (2..).map(|n| folder.join(format!("{name} ({n}).png")));
    std::iter::once(folder.join(format!("{name}.png"))).chain(numbered).find(|f| !f.exists()).unwrap_or_default()
}

/// The folder of Windows for pictures, wherever the user has moved it.
fn pictures_folder() -> PathBuf {
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::UI::Shell::{FOLDERID_Pictures, SHGetKnownFolderPath};
    // Trying the program out must not leave pictures among those of the user.
    if std::env::var_os("KPLAYER_CONFIG_DIR").is_some() {
        return store::data_dir().join("pictures");
    }
    let mut path = std::ptr::null_mut();
    // SAFETY: on success the path is a string that ends in a zero; it is ours to free either way.
    let found = unsafe {
        let result = SHGetKnownFolderPath(&FOLDERID_Pictures, 0, std::ptr::null_mut(), &mut path);
        let found = (result == 0 && !path.is_null()).then(|| {
            let length = (0..).take_while(|&i| *path.add(i) != 0).count();
            String::from_utf16_lossy(std::slice::from_raw_parts(path, length))
        });
        CoTaskMemFree(path.cast());
        found
    };
    found.map(PathBuf::from).unwrap_or_else(|| std::env::home_dir().unwrap_or_default().join("Pictures")).join("kplayer")
}

fn position(mpv: &Mpv) -> f64 {
    mpv.get_f64("time-pos").unwrap_or(0.0)
}

fn duration(mpv: &Mpv) -> f64 {
    mpv.get_f64("duration").unwrap_or(0.0)
}

/// The two ends of the part that is repeated.
fn loop_ends(mpv: &Mpv) -> (Option<f64>, Option<f64>) {
    let end = |name| mpv.get_f64(name).filter(|t| *t >= 0.0);
    (end("ab-loop-a"), end("ab-loop-b"))
}

/// What the I key shows. Never an address: those of servers contain the key of the user.
fn info(mpv: &Mpv) -> String {
    let text = |name: &str| mpv.get_string(name).filter(|t| !t.is_empty());
    let number = |name: &str| mpv.get_f64(name);
    let mut lines = Vec::new();
    let path = text("path").unwrap_or_default();
    let file = Path::new(&path).is_file().then(|| text("filename")).flatten();
    lines.extend(file.or_else(|| text("media-title")).map(|name| format!("Αρχείο: {name}")));
    if let (Some(w), Some(h)) = (number("video-params/w"), number("video-params/h")) {
        let hdr = match text("video-params/gamma").as_deref() {
            Some("pq") => " · HDR10",
            Some("hlg") => " · HLG",
            _ => "",
        };
        let rate = number("container-fps").map(|r| format!(" · {} καρέ/δευτ.", (r * 1000.0).round() / 1000.0)).unwrap_or_default();
        let format = text("video-format").map(|c| format!(" · {}", c.to_uppercase())).unwrap_or_default();
        lines.push(format!("Εικόνα: {w}×{h}{format}{rate}{hdr}"));
        let by = text("hwdec-current").filter(|h| h != "no").map_or("επεξεργαστής".into(), |h| format!("κάρτα γραφικών ({h})"));
        lines.push(format!("Αποκωδικοποίηση: {by}"));
    }
    if let Some(track) = menus::selected(mpv, true) {
        let rate = number("audio-params/samplerate").map(|r| format!(" · {} kHz", r / 1000.0)).unwrap_or_default();
        let name = names::full(&track);
        lines.push(if name.starts_with("Ήχος") { format!("{name}{rate}") } else { format!("Ήχος: {name}{rate}") });
    }
    if let Some(track) = menus::selected(mpv, false) {
        lines.push(format!("Υπότιτλοι: {}", names::full(&track)));
    }
    let rate = number("video-bitrate").unwrap_or(0.0) + number("audio-bitrate").unwrap_or(0.0);
    if rate > 0.0 {
        lines.push(format!("Ρυθμός: {:.1} Mbit/s", rate / 1e6));
    }
    let lost = number("frame-drop-count").unwrap_or(0.0) + number("decoder-frame-drop-count").unwrap_or(0.0);
    lines.push(format!("Χαμένα καρέ: {lost}"));
    lines.join("\n")
}

impl Control {
    pub fn new(mpv: Shared, tx: Sender<Msg>, video: &VideoWindow, controls: &ControlsWindow) -> Self {
        let state = State { prefs: Prefs::load(), ..Default::default() };
        let player = Player::get(controls);
        player.set_translate_local(state.prefs.translate_local);
        player.set_show_left(state.prefs.show_left);
        Self { mpv, tx, video: video.as_weak(), controls: controls.as_weak(), state: RefCell::new(state) }
    }

    fn player(&self, f: impl FnOnce(Player)) {
        if let Some(controls) = self.controls.upgrade() {
            f(Player::get(&controls));
        }
    }

    fn send(&self, msg: Msg) {
        let _ = self.tx.send(msg);
    }

    fn with(&self, f: impl FnOnce(&Mpv)) {
        if let Some(mpv) = self.mpv.borrow().as_ref() {
            f(mpv);
        }
    }

    // ---- What is shown for a moment ----

    fn show(&self, text: &str) {
        self.show_level(text, -1.0);
    }

    fn show_level(&self, text: &str, level: f32) {
        self.state.borrow_mut().osd_until = Some(Instant::now() + osd::SHOWN);
        self.player(|p| {
            p.set_osd_text(text.into());
            p.set_osd_level(level);
        });
    }

    // ---- From the windows ----

    /// Whether the key means something. `outside`: the video window has the keyboard, not the controls.
    pub fn key(&self, text: &str, ctrl: bool, shift: bool, held: bool, outside: bool) -> bool {
        if self.is_asking() {
            // What is typed belongs to the card.
            self.send(Msg::Raise);
            return true;
        }
        let Some(action) = keys::action(text, ctrl, shift) else { return false };
        if !held || action.repeats() {
            self.run(action, true);
        }
        if outside && self.is_asking() {
            self.send(Msg::Raise);
        }
        true
    }

    fn is_asking(&self) -> bool {
        let mut asking = false;
        self.player(|p| asking = p.get_ask() != Ask::None || p.get_panel() != Panel::None);
        asking
    }

    pub fn act(&self, id: &str) {
        if let Some(action) = keys::named(id) {
            self.run(action, false);
        }
    }

    pub fn picked(&self, kind: MenuKind, id: &str) {
        if matches!(kind, MenuKind::More | MenuKind::Context) {
            return self.act(id);
        }
        if let Some(property) = menus::property(kind) {
            self.with(|mpv| run(mpv, &["set", property, id]));
        }
    }

    pub fn click_video(&self, double: bool) {
        let now = Instant::now();
        if !double {
            return self.state.borrow_mut().clicks.click(now);
        }
        if self.state.borrow_mut().clicks.double(now) {
            self.run(Action::Pause, false);
        }
        self.run(Action::Fullscreen, false);
    }

    pub fn wheel(&self, delta: f32, volume: bool) {
        let steps = self.state.borrow_mut().wheel.turn(delta, volume);
        if steps != 0 {
            let steps = f64::from(steps);
            self.run(if volume { Action::Volume(steps * 5.0) } else { Action::Seek(steps * 10.0) }, true);
        }
    }

    /// While dragging, only pictures that can be shown at once; the exact one in the end.
    pub fn scrub(&self, place: f64, done: bool) {
        self.with(|mpv| {
            let whole = duration(mpv);
            if whole <= 0.0 {
                return;
            }
            let seconds = place * whole;
            // Otherwise the bar would jump back until mpv is there.
            self.player(|p| p.set_position(seconds as f32));
            let mut state = self.state.borrow_mut();
            state.scrub = (!done).then_some(seconds);
            if done {
                run(mpv, &["seek", &seconds.to_string(), "absolute+exact"]);
            }
        });
    }

    pub fn set_volume(&self, volume: f64) {
        self.with(|mpv| {
            run(mpv, &["set", "volume", &volume.to_string()]);
            run(mpv, &["set", "mute", "no"]);
        });
        self.player(|p| {
            p.set_volume(volume as f32);
            p.set_muted(false);
        });
    }

    pub fn shift_subs(&self, step: f64) {
        self.run(Action::SubDelay(step), false);
    }

    pub fn shift_audio(&self, step: f64) {
        self.run(Action::AudioDelay(step), false);
    }

    pub fn scale_subs(&self, step: f64) {
        self.with(|mpv| {
            let scale = store::clamp_scale(mpv.get_f64("sub-scale").unwrap_or(1.0) + step);
            self.show(&format!("Μέγεθος υποτίτλων {:.0}%", scale * 100.0));
        });
        self.send(Msg::ScaleSubs(step));
    }

    pub fn move_subs(&self, up: i32) {
        let place = {
            let prefs = &mut self.state.borrow_mut().prefs;
            prefs.sub_place = prefs.sub_place.saturating_add_signed(-up * 5).clamp(HIGHEST, 100);
            prefs.save();
            prefs.sub_place
        };
        self.show(&format!("Θέση υποτίτλων: {}", osd::place_text(place)));
    }

    /// Percent from the top.
    pub fn sub_place(&self) -> u32 {
        self.state.borrow().prefs.sub_place
    }

    pub fn choose_translator(&self, local: bool) {
        let prefs = &mut self.state.borrow_mut().prefs;
        prefs.translate_local = local;
        prefs.save();
        self.player(|p| p.set_translate_local(local));
    }

    pub fn note_show_left(&self) {
        self.player(|p| {
            let prefs = &mut self.state.borrow_mut().prefs;
            prefs.show_left = p.get_show_left();
            prefs.save();
        });
    }

    pub fn go_to_time(&self, text: &str) -> bool {
        let Some(seconds) = osd::read_time(text) else { return false };
        let mut good = false;
        self.with(|mpv| {
            let whole = duration(mpv);
            good = whole <= 0.0 || seconds < whole;
            if good {
                run(mpv, &["seek", &seconds.to_string(), "absolute+exact"]);
                self.show(&clock(seconds));
            }
        });
        good
    }

    // ---- What can be asked for ----

    /// `loud` also names what the buttons show by themselves.
    fn run(&self, action: Action, loud: bool) {
        let (mut live, mut has_file) = (false, false);
        self.player(|p| (live, has_file) = (p.get_live(), p.get_has_file()));
        if !has_file || live && action.needs_time() {
            return;
        }
        match action {
            Action::Page(forward) if live => self.send(Msg::StepChannel(forward)),
            Action::Page(forward) => self.with(|mpv| self.seek(mpv, if forward { 600.0 } else { -600.0 }, false)),
            Action::Next => self.send(Msg::PlayNext),
            Action::FindSubs => self.send(Msg::Subs(Event::Open)),
            Action::GoTo => self.player(|p| {
                p.set_menu(MenuKind::None);
                p.set_panel(Panel::Time);
            }),
            Action::Menu(kind) => self.player(|p| p.set_menu(kind)),
            Action::OpenFile => self.player(|p| p.invoke_open()),
            Action::Fullscreen => {
                if let Some(v) = self.video.upgrade() {
                    v.window().set_fullscreen(!v.window().is_fullscreen());
                }
            }
            Action::Escape => match self.video.upgrade() {
                Some(v) if v.window().is_fullscreen() => v.window().set_fullscreen(false),
                _ => self.send(Msg::Stop),
            },
            Action::OnTop => self.toggle_on_top(),
            Action::Info => {
                let on = !self.state.borrow().info;
                self.state.borrow_mut().info = on;
            }
            _ => self.with(|mpv| self.tell(mpv, action, loud)),
        }
    }

    /// The part that is for mpv.
    fn tell(&self, mpv: &Mpv, action: Action, loud: bool) {
        match action {
            Action::Pause => {
                run(mpv, &["cycle", "pause"]);
                let paused = mpv.get_bool("pause").unwrap_or(false);
                self.player(|p| p.set_paused(paused));
                if loud {
                    self.show(if paused { "Παύση" } else { "Αναπαραγωγή" });
                }
            }
            Action::Seek(step) => self.seek(mpv, step, false),
            Action::SeekExact(step) => self.seek(mpv, step, true),
            Action::Start => {
                run(mpv, &["seek", "0", "absolute"]);
                self.show("Από την αρχή");
            }
            Action::Frame(forward) => {
                run(mpv, &[if forward { "frame-step" } else { "frame-back-step" }]);
                self.show(if forward { "Επόμενο καρέ" } else { "Προηγούμενο καρέ" });
            }
            Action::Volume(step) => {
                let volume = (mpv.get_f64("volume").unwrap_or(100.0) + step).clamp(0.0, 100.0);
                self.set_volume(volume);
                self.show_level(&format!("Ένταση {volume:.0}%"), (volume / 100.0) as f32);
            }
            Action::Mute => {
                run(mpv, &["cycle", "mute"]);
                let muted = mpv.get_bool("mute").unwrap_or(false);
                self.player(|p| p.set_muted(muted));
                if loud {
                    self.show(if muted { "Χωρίς ήχο" } else { "Με ήχο" });
                }
            }
            Action::Speed(faster) => {
                self.set_speed(mpv, menus::next_speed(mpv.get_f64("speed").unwrap_or(1.0), faster));
            }
            Action::NormalSpeed => self.set_speed(mpv, 1.0),
            Action::SubDelay(step) => {
                run(mpv, &["add", "sub-delay", &step.to_string()]);
                self.show(&format!("Καθυστέρηση υποτίτλων {}", osd::delay_text(mpv.get_f64("sub-delay").unwrap_or(0.0))));
            }
            Action::AudioDelay(step) => {
                run(mpv, &["add", "audio-delay", &step.to_string()]);
                self.show(&format!("Καθυστέρηση ήχου {}", osd::delay_text(mpv.get_f64("audio-delay").unwrap_or(0.0))));
            }
            Action::Chapter(forward) => self.step_chapter(mpv, forward),
            Action::Aspect => {
                let next = (self.state.borrow().aspect + 1) % ASPECTS.len();
                self.state.borrow_mut().aspect = next;
                let (name, shape, fill) = ASPECTS[next];
                run(mpv, &["set", "video-aspect-override", shape]);
                run(mpv, &["set", "panscan", fill]);
                self.show(&format!("Αναλογία: {name}"));
            }
            Action::Screenshot => self.take_picture(mpv),
            Action::Loop => self.step_loop(mpv),
            Action::NextSubtitle => self.next_track(mpv, MenuKind::Subtitles),
            Action::NextAudio => self.next_track(mpv, MenuKind::Audio),
            _ => {}
        }
    }

    fn seek(&self, mpv: &Mpv, step: f64, exact: bool) {
        let text = self.state.borrow_mut().steps.add(step, position(mpv), duration(mpv), Instant::now());
        run(mpv, &["seek", &step.to_string(), if exact { "relative+exact" } else { "relative" }]);
        self.show(&text);
    }

    fn set_speed(&self, mpv: &Mpv, speed: f64) {
        run(mpv, &["set", "speed", &speed.to_string()]);
        self.show(&format!("Ταχύτητα {}", menus::speed_text(speed)));
    }

    fn step_chapter(&self, mpv: &Mpv, forward: bool) {
        let chapters = menus::chapters(mpv);
        if chapters.is_empty() {
            return self.show("Το βίντεο δεν έχει κεφάλαια");
        }
        let now = mpv.get_f64("chapter").unwrap_or(0.0).max(0.0) as usize;
        // Past the last one the film would end.
        let to = if forward { now + 1 } else { now.saturating_sub(1) };
        if let Some(chapter) = chapters.get(to) {
            run(mpv, &["set", "chapter", &to.to_string()]);
            self.show(&chapter.title);
        }
    }

    /// The beginning, then the end, then neither.
    fn step_loop(&self, mpv: &Mpv) {
        let now = position(mpv);
        match loop_ends(mpv) {
            (None, _) => {
                run(mpv, &["set", "ab-loop-a", &now.to_string()]);
                self.show(&format!("Επανάληψη από {} · L για το τέλος", clock(now)));
            }
            (Some(from), None) => {
                run(mpv, &["set", "ab-loop-b", &now.to_string()]);
                self.show(&format!("Επανάληψη {} – {}", clock(from.min(now)), clock(from.max(now))));
            }
            _ => {
                run(mpv, &["set", "ab-loop-a", "no"]);
                run(mpv, &["set", "ab-loop-b", "no"]);
                self.show("Χωρίς επανάληψη");
            }
        }
    }

    fn next_track(&self, mpv: &Mpv, kind: MenuKind) {
        let audio = kind == MenuKind::Audio;
        let rows = menus::rows(kind, mpv, &[]);
        let next = rows.iter().position(|r| r.checked).map_or(0, |i| i + 1) % rows.len().max(1);
        let (Some(row), Some(property)) = (rows.get(next), menus::property(kind)) else {
            return self.show("Χωρίς ήχο στο βίντεο");
        };
        if !audio && rows.len() == 1 {
            return self.show("Το βίντεο δεν έχει υπότιτλους");
        }
        run(mpv, &["set", property, &row.id]);
        self.show(&if audio { format!("Ήχος: {}", row.text) } else { format!("Υπότιτλοι: {}", row.text) });
    }

    pub fn is_on_top(&self) -> bool {
        self.state.borrow().on_top
    }

    fn toggle_on_top(&self) {
        let on = !self.state.borrow().on_top;
        self.state.borrow_mut().on_top = on;
        if let Some(v) = self.video.upgrade() {
            // The controls belong to that window and go with it.
            let level = if on { WindowLevel::AlwaysOnTop } else { WindowLevel::Normal };
            v.window().with_winit_window(|w| w.set_window_level(level));
        }
        self.show(if on { "Πάντα μπροστά" } else { "Όχι πάντα μπροστά" });
    }

    fn take_picture(&self, mpv: &Mpv) {
        let folder = pictures_folder();
        if let Err(e) = std::fs::create_dir_all(&folder) {
            return self.show(&format!("Δεν αποθηκεύτηκε: {e}"));
        }
        let title = mpv.get_string("media-title").unwrap_or_default();
        let file = free_file(&folder, &format!("{} {}", file_name(&title), clock(position(mpv)).replace(':', ".")));
        let mut state = self.state.borrow_mut();
        state.shot += 1;
        let number = state.shot;
        if mpv.command_reply(number, &["screenshot-to-file", &file.to_string_lossy(), "subtitles"]).is_ok() {
            state.shots.push((number, file));
        }
    }

    // ---- From mpv ----

    pub fn reply(&self, number: u64, result: &kplayer_mpv::Result<()>) {
        let file = {
            let shots = &mut self.state.borrow_mut().shots;
            let Some(at) = shots.iter().position(|(n, _)| *n == number) else { return };
            shots.remove(at).1
        };
        match result {
            Ok(()) => self.show(&format!("Αποθηκεύτηκε: Εικόνες\\kplayer\\{}", file.file_name().unwrap_or_default().to_string_lossy())),
            Err(e) => self.show(&format!("Δεν αποθηκεύτηκε η εικόνα: {e}")),
        }
    }

    /// mpv has set its own part back.
    pub fn file_loaded(&self) {
        let mut state = self.state.borrow_mut();
        state.aspect = 0;
        state.scrub = None;
    }

    /// On every tick: what waits for its time.
    pub fn tick(&self) {
        let now = Instant::now();
        let single = self.state.borrow_mut().clicks.is_single(now);
        if single {
            self.run(Action::Pause, false);
        }
        let over = self.state.borrow_mut().osd_until.take_if(|t| now >= *t).is_some();
        if over {
            self.player(|p| p.set_osd_text("".into()));
        }
        let mut state = self.state.borrow_mut();
        if state.scrub.is_some() && state.scrubbed.is_none_or(|t| now - t >= SCRUB_EVERY) {
            state.scrubbed = Some(now);
            if let Some(seconds) = state.scrub.take() {
                self.with(|mpv| drop(mpv.command_async(&["seek", &seconds.to_string(), "absolute+keyframes"])));
            }
        }
    }

    /// The parts of the player that only this knows. About ten times a second.
    pub fn refresh(&self, mpv: &Mpv, player: &Player) {
        let state = self.state.borrow();
        let info = if state.info { info(mpv) } else { String::new() };
        player.set_info_text(info.into());
        player.set_sub_place_text(osd::place_text(state.prefs.sub_place).into());
        player.set_audio_delay_text(osd::delay_text(mpv.get_f64("audio-delay").unwrap_or(0.0)).into());
        let whole = duration(mpv);
        let place = |end: Option<f64>| end.filter(|_| whole > 0.0).map_or(-1.0, |e| (e / whole) as f32);
        let (a, b) = loop_ends(mpv);
        // In whatever order they were set.
        let (a, b) = if let (Some(x), Some(y)) = (a, b) { (Some(x.min(y)), Some(x.max(y))) } else { (a, b) };
        player.set_loop_a(place(a));
        player.set_loop_b(place(b));
    }

    /// What the list of the right click has to know.
    pub fn now(&self, mpv: &Mpv, player: &Player) -> Now {
        let state = self.state.borrow();
        let (a, b) = loop_ends(mpv);
        Now {
            paused: player.get_paused(),
            live: player.get_live(),
            next: !player.get_next_title().is_empty(),
            chapters: player.get_has_chapters(),
            muted: player.get_muted(),
            fullscreen: player.get_fullscreen(),
            looping: a.is_some() || b.is_some(),
            on_top: state.on_top,
            info: state.info,
            aspect: ASPECTS[state.aspect].0,
            speed: menus::speed_text(mpv.get_f64("speed").unwrap_or(1.0)),
        }
    }
}

/// Commands that fail, like seeking without a file, do no harm.
fn run(mpv: &Mpv, args: &[&str]) {
    #[cfg(debug_assertions)]
    eprintln!("command: {args:?}");
    if let Err(e) = mpv.command(args) {
        eprintln!("mpv: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_become_file_names() {
        assert_eq!(file_name("Σειρά S01E02 · Ποιος; / Τι?"), "Σειρά S01E02 · Ποιος; Τι");
        assert_eq!(file_name("..."), "kplayer");
        assert_eq!(file_name(r"C:\a\b"), "C a b");
    }

    #[test]
    fn damaged_choices_give_the_usual_ones() {
        let read: Prefs = serde_json::from_str(r#"{"show_left":true}"#).unwrap();
        assert_eq!(read, Prefs { show_left: true, ..Default::default() });
    }
}
