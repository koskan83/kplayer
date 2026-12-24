#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod download;
mod files;
mod images;
mod instance;
mod menus;
mod overlay;
mod pages;
mod previews;
mod sources;
mod store;
mod translation;
mod web;

use app::{App, Msg};
use kplayer_mpv::{Event, Mpv};
use pages::clock;
use slint::winit_030::{EventResult, WinitWindowAccessor, winit::event::WindowEvent};
use slint::{CloseRequestResponse, ComponentHandle, Global, ModelRc, Timer, TimerMode, VecModel};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc::{Sender, channel};
use std::time::Duration;

slint::include_modules!();

type Shared = Rc<RefCell<Option<Mpv>>>;

/// libmpv next to the executable, or in `vendor/mpv` while developing.
fn libmpv_path() -> PathBuf {
    const NAME: &str = "libmpv-2.dll";
    let beside_exe = std::env::current_exe().ok().and_then(|p| Some(p.parent()?.join(NAME)));
    match beside_exe {
        Some(p) if p.exists() => p,
        _ => PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../vendor/mpv")).join(NAME),
    }
}

fn start_mpv(window: isize) -> kplayer_mpv::Result<Mpv> {
    let window = window.to_string();
    let options = [
            ("wid", window.as_str()),
            ("vo", "gpu-next"),
            ("hwdec", "auto-safe"),
            ("target-colorspace-hint", "yes"),
            ("keep-open", "yes"),
            // Seeking back from the end plays on.
            ("keep-open-pause", "no"),
            ("osc", "no"),
            ("input-default-bindings", "no"),
            ("input-vo-keyboard", "no"),
            ("input-cursor", "no"),
            ("reset-on-next-file", "sub-delay,speed"),
            // Keyboard media keys and the media panel of Windows.
            ("input-media-keys", "yes"),
            ("media-controls", "yes"),
            ("slang", "el,ell,gre,gr,en,eng"),
            ("sub-auto", "fuzzy"),
            // Valid UTF-8 is kept; anything else is read as Windows Greek.
            ("sub-codepage", "cp1253"),
            // Web pages are not looked into with other programs.
            ("ytdl", "no"),
    ];
    let mpv = Mpv::new(&libmpv_path(), &options)?;
    for (key, command) in [
        ("PLAYPAUSE", "cycle pause"),
        ("PLAY", "set pause no"),
        ("PLAYONLY", "set pause no"),
        ("PAUSE", "set pause yes"),
        ("PAUSEONLY", "set pause yes"),
        ("STOP", "stop"),
        ("FORWARD", "seek 10"),
        ("REWIND", "seek -10"),
        ("NEXT", "script-message kplayer next"),
        ("PREV", "seek 0 absolute"),
    ] {
        mpv.command(&["keybind", key, command])?;
    }
    Ok(mpv)
}

/// What the lists show now, so that they are only replaced when something changed.
#[derive(Default)]
struct Shown {
    menu: MenuKind,
    rows: Vec<MenuRow>,
}

impl Shown {
    fn update_menu(&mut self, chapters: &[menus::Chapter], mpv: &Mpv, controls: &ControlsWindow) {
        let player = Player::get(controls);
        let menu = player.get_menu();
        let rows = menus::rows(menu, mpv, chapters);
        if menu != self.menu || rows != self.rows {
            player.set_menu_rows(ModelRc::new(VecModel::from(rows.clone())));
            player.set_rows_for(menu);
            (self.menu, self.rows) = (menu, rows);
        }
    }
}

fn mark_chapters(chapters: &[menus::Chapter], mpv: &Mpv, controls: &ControlsWindow) {
    let duration = mpv.get_f64("duration").unwrap_or(0.0);
    let marks: Vec<f32> = chapters
        .iter()
        .filter(|c| c.start > 0.0 && c.start < duration)
        .map(|c| (c.start / duration) as f32)
        .collect();
    let player = Player::get(controls);
    player.set_has_chapters(!chapters.is_empty());
    player.set_marks(ModelRc::new(VecModel::from(marks)));
}

fn track_label(mpv: &Mpv, kind: &str) -> String {
    match mpv.get_string(kind).as_deref() {
        None | Some("no") => "όχι".into(),
        Some(id) => mpv
            .get_string(&format!("current-tracks/{kind_name}/lang", kind_name = if kind == "aid" { "audio" } else { "sub" }))
            .unwrap_or_else(|| id.to_string()),
    }
}

/// Both windows have their own copy of the `Player` global, so updates go to each.
fn for_each_player(video: &VideoWindow, controls: &ControlsWindow, f: impl Fn(Player)) {
    f(Player::get(video));
    f(Player::get(controls));
}

fn refresh(app: &mut App, shown: &mut Shown, mpv: &Mpv, video: &VideoWindow, controls: &ControlsWindow) {
    for event in mpv.poll_events() {
        let message = match event {
            Event::FileLoaded => {
                app.file_loaded(mpv);
                mark_chapters(&app.chapters, mpv, controls);
                String::new()
            }
            Event::PlaybackFailed(e) => {
                app.playback_failed();
                format!("Η αναπαραγωγή απέτυχε: {e}")
            }
            Event::Message(words) => {
                if words == ["kplayer", "next"] {
                    app.handle(Msg::PlayNext, Some(mpv));
                }
                continue;
            }
            Event::Error(line) => {
                eprintln!("mpv: {line}");
                continue;
            }
            Event::Shutdown => continue,
        };
        for_each_player(video, controls, |p| p.set_message(message.as_str().into()));
    }
    app.watch(mpv);
    app.watch_translation(mpv);
    let position = mpv.get_f64("time-pos").unwrap_or(0.0);
    let duration = mpv.get_f64("duration").unwrap_or(0.0);
    let has_file = mpv.get_bool("idle-active") == Some(false);
    let paused = mpv.get_bool("pause").unwrap_or(true);
    let volume = mpv.get_f64("volume").unwrap_or(100.0);
    let muted = mpv.get_bool("mute").unwrap_or(false);
    let title = mpv.get_string("media-title").unwrap_or_default();
    let delay = mpv.get_f64("sub-delay").unwrap_or(0.0);
    let speed = menus::speed_text(mpv.get_f64("speed").unwrap_or(1.0));
    let scale = mpv.get_f64("sub-scale").unwrap_or(1.0);
    let (audio, sub) = (track_label(mpv, "aid"), track_label(mpv, "sid"));
    for_each_player(video, controls, |p| {
        p.set_position(position as f32);
        p.set_duration(duration as f32);
        p.set_has_file(has_file);
        p.set_paused(paused);
        p.set_volume(volume as f32);
        p.set_muted(muted);
        p.set_title(title.as_str().into());
        p.set_time_text(format!("{} / {}", clock(position), clock(duration)).into());
        p.set_sub_delay_text(format!("{delay:+.1}s").into());
        p.set_speed_text(speed.as_str().into());
        p.set_sub_scale_text(format!("{:.0}%", scale * 100.0).into());
        p.set_audio_text(audio.as_str().into());
        p.set_sub_text(sub.as_str().into());
    });
    if !has_file {
        let player = Player::get(controls);
        player.set_menu(MenuKind::None);
        player.set_hover_at(-1.0);
        player.set_ask(Ask::None);
    }
    shown.update_menu(&app.chapters, mpv, controls);
    let player = Player::get(controls);
    player.set_next_title(app.next_title().into());
    player.set_countdown(app.countdown());
    player.set_translation_status(app.translation_status().into());
}

/// Height of the control bar in player.slint, plus a small gap.
const BAR_HEIGHT: f32 = 120.0;

/// `sub-pos` (percent from the top) that keeps subtitles clear of the control bar.
fn subtitle_position(bar_visible: bool, window_height: f32) -> u32 {
    if bar_visible && window_height > BAR_HEIGHT {
        ((1.0 - BAR_HEIGHT / window_height) * 100.0) as u32
    } else {
        100
    }
}

fn pick_file(tx: &Sender<Msg>) {
    if let Some(path) = rfd::FileDialog::new().pick_file() {
        let _ = tx.send(Msg::OpenFile(path.to_string_lossy().into_owned()));
    }
}

fn connect_library(library: Library, tx: &Sender<Msg>) {
    macro_rules! forward {
        ($($on:ident($($arg:ident),*) => $msg:expr;)*) => {$({
            let tx = tx.clone();
            library.$on(move |$($arg),*| { let _ = tx.send($msg); });
        })*};
    }
    forward! {
        on_connect(url) => Msg::Connect(url.into());
        on_change_server() => Msg::ChangeServer;
        on_sign_in(user, password) => Msg::SignIn(user.into(), password.into());
        on_sign_out() => Msg::SignOut;
        on_begin_plex() => Msg::BeginPlex;
        on_open_plex_link() => Msg::OpenPlexLink;
        on_sign_out_plex() => Msg::SignOutPlex;
        on_web_step(forward) => Msg::WebStep { forward };
        on_go(id) => Msg::Go(id.into());
        on_begin_sign_in() => Msg::BeginSignIn;
        on_back() => Msg::Back;
        on_refresh() => Msg::Refresh;
        on_search(term) => Msg::Search(term.into());
        on_search_site(id) => Msg::SearchSite(id.into());
        on_open(id) => Msg::Open(id.into());
        on_play(id, restart) => Msg::Play { id: id.into(), restart };
        on_need_image(id) => Msg::NeedImage(id.into());
        on_begin_download() => Msg::BeginDownload;
        on_start_download(quality, whole) => Msg::StartDownload { quality, whole };
        on_close_download() => Msg::CloseDownload;
        on_show_download() => Msg::ShowDownload;
        on_play_download() => Msg::PlayDownload;
    }
    let t = tx.clone();
    library.on_open_file(move || pick_file(&t));
    let t = tx.clone();
    library.on_pick_download_folder(move |now| {
        if let Some(path) = rfd::FileDialog::new().set_directory(now.as_str()).pick_folder() {
            let _ = t.send(Msg::DownloadFolder(path.to_string_lossy().into_owned()));
        }
    });
}

fn connect(player: Player, tx: &Sender<Msg>, mpv: &Shared, video: &slint::Weak<VideoWindow>) {
    // Failed commands (e.g. seeking with no file) are harmless; log them for development.
    let run = {
        let mpv = mpv.clone();
        move |args: &[&str]| {
            #[cfg(debug_assertions)]
            eprintln!("command: {args:?}");
            if let Some(Err(e)) = mpv.borrow().as_ref().map(|m| m.command(args)) {
                eprintln!("mpv: {e}");
            }
        }
    };
    let t = tx.clone();
    player.on_open(move || pick_file(&t));
    let t = tx.clone();
    player.on_stop(move || {
        let _ = t.send(Msg::Stop);
    });
    let r = run.clone();
    player.on_toggle_pause(move || r(&["cycle", "pause"]));
    let r = run.clone();
    player.on_seek_to(move |s| r(&["seek", &s.to_string(), "absolute"]));
    let r = run.clone();
    player.on_seek_by(move |s| r(&["seek", &s.to_string(), "relative"]));
    let r = run.clone();
    player.on_set_volume(move |v| {
        r(&["set", "volume", &v.to_string()]);
        r(&["set", "mute", "no"]);
    });
    let r = run.clone();
    player.on_toggle_mute(move || r(&["cycle", "mute"]));
    let r = run.clone();
    player.on_pick(move |menu, id| {
        if let Some(property) = menus::property(menu) {
            r(&["set", property, &id]);
        }
    });
    let (r, m) = (run.clone(), mpv.clone());
    player.on_step_speed(move |faster| {
        let now = m.borrow().as_ref().and_then(|m| m.get_f64("speed")).unwrap_or(1.0);
        r(&["set", "speed", &menus::next_speed(now, faster).to_string()]);
    });
    let (r, m) = (run.clone(), mpv.clone());
    player.on_step_chapter(move |forward| {
        if !forward {
            r(&["add", "chapter", "-1"]);
        } else if m.borrow().as_ref().is_some_and(menus::has_next_chapter) {
            r(&["add", "chapter", "1"]);
        }
    });
    let t = tx.clone();
    player.on_scale_subs(move |s| {
        let _ = t.send(Msg::ScaleSubs(s.into()));
    });
    let t = tx.clone();
    player.on_play_next(move || {
        let _ = t.send(Msg::PlayNext);
    });
    let t = tx.clone();
    player.on_hover(move |place| {
        let _ = t.send(Msg::Hover(place.into()));
    });
    let t = tx.clone();
    player.on_translate(move |local| {
        let _ = t.send(Msg::Translate { local });
    });
    let t = tx.clone();
    player.on_save_key(move |key, model| {
        let _ = t.send(Msg::SaveKey(key.into(), model.into()));
    });
    let t = tx.clone();
    player.on_open_settings(move || {
        let _ = t.send(Msg::GeminiSettings);
    });
    let t = tx.clone();
    player.on_forget_key(move || {
        let _ = t.send(Msg::ForgetKey);
    });
    let t = tx.clone();
    player.on_fetch_model(move || {
        let _ = t.send(Msg::FetchModel);
    });
    let t = tx.clone();
    player.on_stop_translating(move || {
        let _ = t.send(Msg::StopTranslating);
    });
    player.on_shift_subs(move |s| run(&["add", "sub-delay", &s.to_string()]));
    let v = video.clone();
    player.on_toggle_fullscreen(move || {
        if let Some(v) = v.upgrade() {
            v.window().set_fullscreen(!v.window().is_fullscreen());
        }
    });
    let (v, t) = (video.clone(), tx.clone());
    player.on_escape(move || match v.upgrade() {
        Some(v) if v.window().is_fullscreen() => v.window().set_fullscreen(false),
        _ => {
            let _ = t.send(Msg::Stop);
        }
    });
}

/// Collects files dropped on the window; Windows reports them one by one.
fn collect_drops(window: &slint::Window, drops: &Rc<RefCell<Vec<String>>>) {
    let drops = drops.clone();
    window.on_winit_window_event(move |_, event| {
        if let WindowEvent::DroppedFile(path) = event {
            drops.borrow_mut().push(path.to_string_lossy().into_owned());
        }
        EventResult::Propagate
    });
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let file = std::env::args().nth(1).map(|f| files::full(&f));
    let address = instance::address();
    if instance::hand_over(&address, file.as_deref().unwrap_or("")) {
        return Ok(());
    }
    let video = VideoWindow::new()?;
    let controls = ControlsWindow::new()?;
    let mpv: Shared = Rc::default();
    let (tx, messages) = channel();
    instance::listen(&address, tx.clone());
    for_each_player(&video, &controls, |p| connect(p, &tx, &mpv, &video.as_weak()));
    connect_library(Library::get(&controls), &tx);
    let app = Rc::new(RefCell::new(App::new(&controls, tx.clone())));

    video.window().on_close_requested(|| {
        let _ = slint::quit_event_loop();
        CloseRequestResponse::HideWindow
    });
    controls.window().on_close_requested(|| {
        let _ = slint::quit_event_loop();
        CloseRequestResponse::HideWindow
    });
    let drops = Rc::default();
    collect_drops(video.window(), &drops);
    collect_drops(controls.window(), &drops);
    app.borrow().place_window(video.window());
    video.show()?;

    // Native handles exist only once the event loop is running, so setup happens on a tick.
    let timer = Timer::default();
    let (v, c, m, a) = (video.as_weak(), controls.as_weak(), mpv.clone(), app.clone());
    let mut link: Option<overlay::Link> = None;
    let mut ticks = 0u32;
    let mut mpv_started = false;
    let mut sub_pos = 100;
    let mut shown = Shown::default();
    timer.start(TimerMode::Repeated, Duration::from_millis(16), move || {
        let (Some(v), Some(c)) = (v.upgrade(), c.upgrade()) else { return };
        if link.is_none() {
            // The controls appear only once there is a video window to sit on.
            if overlay::is_ready(v.window()) && !c.window().is_visible() {
                let _ = c.show();
            }
            link = overlay::Link::new(v.window(), c.window());
            return;
        }
        let Some(link) = &mut link else { return };
        link.sync();
        if !mpv_started {
            mpv_started = true;
            match start_mpv(link.video_handle()) {
                Ok(player) => {
                    a.borrow().apply_settings(&player);
                    if let Some(f) = &file {
                        let _ = tx.send(Msg::OpenFile(f.clone()));
                    }
                    *m.borrow_mut() = Some(player);
                }
                Err(e) => {
                    let text = format!("Δεν φορτώθηκε το mpv: {e}");
                    eprintln!("{text}");
                    Player::get(&c).set_message(text.into());
                }
            }
        }
        let dropped = std::mem::take(&mut *drops.borrow_mut());
        if !dropped.is_empty() {
            let _ = tx.send(Msg::Dropped(dropped));
        }
        let mut app = a.borrow_mut();
        app.set_width(c.window().size().width as f32 / c.window().scale_factor());
        for msg in messages.try_iter() {
            if matches!(msg, Msg::Raise) {
                link.raise();
                continue;
            }
            app.handle(msg, m.borrow().as_ref());
        }
        app.arrange_web(v.window(), &c);
        ticks = ticks.wrapping_add(1);
        if ticks % 6 == 0 {
            app.note_window(v.window(), link);
            if let Some(player) = m.borrow().as_ref() {
                refresh(&mut app, &mut shown, player, &v, &c);
                let height = c.window().size().height as f32 / c.window().scale_factor();
                let wanted = subtitle_position(c.get_visible_controls(), height);
                if wanted != sub_pos && player.set("sub-pos", &wanted.to_string()).is_ok() {
                    sub_pos = wanted;
                }
            }
        }
    });

    slint::run_event_loop()?;
    timer.stop();
    app.borrow_mut().shut_down(mpv.borrow().as_ref());
    // Stop mpv before its host window is destroyed.
    mpv.borrow_mut().take();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::subtitle_position;

    #[test]
    fn subtitles_move_above_the_bar() {
        assert_eq!(subtitle_position(false, 600.0), 100);
        assert_eq!(subtitle_position(true, 600.0), 80);
        assert_eq!(subtitle_position(true, 100.0), 100);
    }
}
