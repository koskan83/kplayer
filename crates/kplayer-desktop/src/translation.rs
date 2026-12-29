//! Greek subtitles made while the video plays: where the original comes from, and how the
//! growing translation reaches mpv.

use crate::app::Msg;
use crate::sources::Client;
use crate::store;
use kplayer_jellyfin::{Stream, is_english, is_greek};
use kplayer_mpv::Mpv;
use kplayer_translate::{Cue, Gemini, Job, Local, Problem, Update, cache_name, gemini, mkv, model, save, subs};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

/// mpv has to read the file again for new lines. That is done shortly before they are needed.
const AHEAD_MS: u64 = 20_000;
const AT_LEAST_EVERY: Duration = Duration::from_secs(30);
const AT_MOST_EVERY: Duration = Duration::from_secs(3);
/// Subtitles that are pictures have no text to translate.
const PICTURES: [&str; 6] =
    ["hdmv_pgs_subtitle", "dvd_subtitle", "dvb_subtitle", "dvb_teletext", "xsub", "arib_caption"];

#[derive(Debug, Clone, PartialEq)]
pub enum With {
    Gemini { model: String, key: String },
    Local,
}

impl With {
    /// What the list of subtitles calls the translation.
    pub fn title(&self) -> &'static str {
        if *self == With::Local { "Μετάφραση (τοπική)" } else { "Μετάφραση (Gemini)" }
    }

    fn name(&self) -> &'static str {
        if *self == With::Local { "local" } else { "gemini" }
    }
}

/// Where the text of a subtitle can be read.
pub enum Source {
    Server(Client, String),
    File(PathBuf),
    /// The file, and which of its subtitle tracks.
    Mkv(PathBuf, usize),
    /// The same, for a file that is read from its server.
    RemoteMkv(Client, String, usize),
}

impl Source {
    fn read(&self, stop: &AtomicBool) -> Result<Vec<Cue>, String> {
        let bytes = match self {
            Source::Server(client, url) => client.subtitle(url).map_err(|e| format!("Δεν ήρθαν οι υπότιτλοι από τον server: {e}"))?,
            Source::File(path) => std::fs::read(path).map_err(|e| format!("Δεν διαβάστηκαν οι υπότιτλοι: {e}"))?,
            Source::Mkv(path, nth) => return mkv::read(path, *nth, stop),
            Source::RemoteMkv(client, url, nth) => {
                let file = client.open(url).map_err(|e| format!("Δεν διαβάστηκε το βίντεο από τον server: {e}"))?;
                return mkv::read_from(file, *nth, stop);
            }
        };
        Ok(subs::parse(&subs::decode(&bytes)))
    }
}

/// A subtitle track as mpv describes it.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Track {
    pub id: String,
    language: String,
    pub codec: String,
    pub selected: bool,
    /// The file it was added from; empty when it is inside the video.
    pub file: String,
}

pub(crate) fn tracks(mpv: &Mpv) -> Vec<Track> {
    let count = mpv.get_f64("track-list/count").unwrap_or(0.0) as usize;
    let get = |i: usize, what: &str| mpv.get_string(&format!("track-list/{i}/{what}")).unwrap_or_default();
    let subs = (0..count).filter(|i| get(*i, "type") == "sub");
    subs.map(|i| Track {
        id: get(i, "id"),
        language: get(i, "lang"),
        codec: get(i, "codec"),
        // The second one is only read, for the live translation.
        selected: get(i, "selected") == "yes" && get(i, "main-selection") != "1",
        file: get(i, "external-filename"),
    })
    .collect()
}

/// The track to translate: the one on screen, else English, else any other text.
pub(crate) fn choose(tracks: &[Track], english_only: bool) -> Result<usize, &'static str> {
    let text = |t: &Track| !PICTURES.contains(&t.codec.as_str()) && !is_greek(&t.language) && !t.language.starts_with("el-");
    let english = |t: &Track| is_english(&t.language) || t.language.starts_with("en-");
    let usable = |t: &Track| text(t) && (!english_only || english(t) || t.language.is_empty() || t.language == "und");
    let rank = |t: &Track| (t.selected, english(t));
    match (0..tracks.len()).rev().filter(|i| usable(&tracks[*i])).max_by_key(|i| rank(&tracks[*i])) {
        Some(i) => Ok(i),
        None if tracks.iter().any(text) => Err("Η τοπική μετάφραση ξέρει μόνο αγγλικά. Για άλλες γλώσσες χρησιμοποίησε το Gemini."),
        None if tracks.is_empty() => Err("Το βίντεο δεν έχει υπότιτλους για μετάφραση."),
        None => Err("Δεν υπάρχουν υπότιτλοι σε μορφή κειμένου για μετάφραση."),
    }
}

/// Whether all these subtitle files have reached mpv.
pub fn have_arrived(mpv: &Mpv, files: usize) -> bool {
    tracks(mpv).iter().filter(|t| !t.file.is_empty()).count() >= files
}

/// Finds the subtitle to translate for what is playing.
pub fn source(mpv: &Mpv, stream: Option<(&Client, &Stream)>, with: &With) -> Result<Source, String> {
    let tracks = tracks(mpv);
    let chosen = choose(&tracks, *with == With::Local)?;
    let track = &tracks[chosen];
    let nth = tracks[..chosen].iter().filter(|t| t.file.is_empty()).count();
    if let Some((client, stream)) = stream {
        let known = match track.file.as_str() {
            "" => stream.embedded.get(nth),
            file => stream.subtitles.iter().map(|s| &s.url).find(|url| *url == file),
        };
        if let Some(url) = known {
            return Ok(Source::Server(client.clone(), url.clone()));
        }
        if track.file.is_empty() && !client.is_jellyfin() && stream.url.to_ascii_lowercase().ends_with(".mkv") {
            return Ok(Source::RemoteMkv(client.clone(), stream.url.clone(), nth));
        }
    }
    if !track.file.is_empty() {
        return Ok(Source::File(track.file.clone().into()));
    }
    let path = PathBuf::from(mpv.get_string("path").unwrap_or_default());
    match path.extension().and_then(|e| e.to_str()) {
        Some(e) if e.eq_ignore_ascii_case("mkv") && path.is_file() => Ok(Source::Mkv(path, nth)),
        _ => Err("Υπότιτλοι μέσα στο βίντεο μεταφράζονται μόνο από αρχεία mkv ή από το Jellyfin.".into()),
    }
}

pub struct Translation {
    pub id: u64,
    pub with: With,
    stop: Arc<AtomicBool>,
    position: Arc<AtomicU64>,
    cues: Arc<Vec<Cue>>,
    /// The translated file that mpv shows.
    file: PathBuf,
    done: HashMap<usize, String>,
    /// Lines that mpv has not seen yet.
    fresh: HashSet<usize>,
    written: Option<Instant>,
    waiting: bool,
    finished: bool,
    /// Ended early; asking again carries on.
    cut_short: bool,
}

impl Drop for Translation {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

pub(crate) fn path_text(path: &std::path::Path) -> String {
    path.to_string_lossy().replace('/', "\\")
}

impl Translation {
    pub fn start(id: u64, with: With, source: Source, position: f64, tx: &Sender<Msg>) -> Self {
        let this = Self {
            id,
            with: with.clone(),
            stop: Arc::default(),
            position: Arc::new(AtomicU64::new((position * 1000.0) as u64)),
            cues: Arc::default(),
            file: PathBuf::new(),
            done: HashMap::new(),
            fresh: HashSet::new(),
            written: None,
            waiting: false,
            finished: false,
            cut_short: false,
        };
        let (stop, position, tx) = (this.stop.clone(), this.position.clone(), tx.clone());
        std::thread::spawn(move || {
            let send = |update| drop(tx.send(Msg::Translated(id, update)));
            let cues = match source.read(&stop) {
                Ok(cues) if cues.is_empty() => return send(Update::Failed("Οι υπότιτλοι δεν έχουν κείμενο που να διαβάζεται.".into())),
                Ok(cues) => Arc::new(cues),
                Err(e) => return send(Update::Failed(e)),
            };
            let cache = store::data_dir().join("translations");
            let file = cache.join(cache_name(&cues, with.name())).with_extension("srt");
            let _ = tx.send(Msg::Translating(id, cues.clone(), file));
            let job = Job { cues, cache, position, stop };
            match &with {
                With::Local => job.run(with.name(), || Local::load(&store::model_dir()), send),
                With::Gemini { model, key } => {
                    let address = store::address("KPLAYER_GEMINI_URL", gemini::ADDRESS);
                    job.run(with.name(), || Ok::<_, Problem>(Gemini::new(&address, model, key)), send)
                }
            }
        });
        this
    }

    pub fn ready(&mut self, cues: Arc<Vec<Cue>>, file: PathBuf) {
        (self.cues, self.file) = (cues, file);
    }

    /// Gives back what went wrong, if something did.
    pub fn update(&mut self, update: Update) -> Option<String> {
        self.waiting = matches!(update, Update::Waiting(_));
        match update {
            Update::Lines(lines) => {
                self.fresh.extend(lines.iter().map(|(i, _)| *i));
                self.done.extend(lines);
            }
            Update::Waiting(_) => {}
            Update::Done => self.finished = true,
            Update::Failed(text) => {
                (self.finished, self.cut_short) = (true, true);
                return Some(text);
            }
        }
        None
    }

    /// Keeps what there is and asks for no more.
    pub fn halt(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        (self.finished, self.cut_short) = (true, true);
    }

    pub fn status(&self) -> String {
        if self.finished {
            return String::new();
        }
        if self.cues.is_empty() {
            return "Διαβάζονται οι υπότιτλοι…".into();
        }
        if self.waiting {
            return format!("Το Gemini ζήτησε αναμονή · {} από {}", self.done.len(), self.cues.len());
        }
        format!("Μετάφραση στα ελληνικά: {} από {}", self.done.len(), self.cues.len())
    }

    fn due(&self, position: u64) -> bool {
        let Some(written) = self.written else { return !self.fresh.is_empty() };
        let needed = |i: &usize| {
            let cue = &self.cues[*i];
            cue.end >= position && cue.start <= position + AHEAD_MS
        };
        let age = written.elapsed();
        !self.fresh.is_empty()
            && (self.finished || age >= AT_LEAST_EVERY || age >= AT_MOST_EVERY && self.fresh.iter().any(needed))
    }

    fn write(&mut self) -> std::io::Result<()> {
        save(&self.file, subs::write(&self.cues, |i| self.done.get(&i).cloned()).as_bytes())?;
        self.fresh.clear();
        self.written = Some(Instant::now());
        Ok(())
    }

    /// Hands new lines to mpv when it needs them.
    pub fn watch(&mut self, mpv: &Mpv) {
        let position = (mpv.get_f64("time-pos").unwrap_or(0.0) * 1000.0) as u64;
        self.position.store(position, Ordering::Relaxed);
        if !self.due(position) {
            return;
        }
        let track = self.track(mpv);
        // Reading a track again also switches to it, so wait while another one is on.
        if self.written.is_some() && track.as_ref().is_some_and(|t| !t.selected) {
            return;
        }
        let result = self.write().map_err(|e| e.to_string()).and_then(|()| {
            let command = |args: &[&str]| mpv.command(args).map_err(|e| e.to_string());
            match &track {
                Some(track) => command(&["sub-reload", &track.id]),
                None => {
                    command(&["sub-add", &path_text(&self.file), "select", self.with.title(), "el"])
                }
            }
        });
        if let Err(e) = result {
            eprintln!("translated subtitles: {e}");
        }
    }

    fn track(&self, mpv: &Mpv) -> Option<Track> {
        let file = path_text(&self.file);
        tracks(mpv).into_iter().find(|t| !t.file.is_empty() && t.file.replace('/', "\\") == file)
    }

    /// Whether the user is watching with it: not stopped, and no other subtitle chosen.
    pub fn is_wanted(&self, mpv: &Mpv) -> bool {
        !self.cut_short && self.track(mpv).is_none_or(|t| t.selected)
    }

    /// Switches to the translation, unless it has to be started again.
    pub fn show(&self, mpv: &Mpv) -> bool {
        if self.cut_short {
            return false;
        }
        if let Some(track) = self.track(mpv) {
            let _ = mpv.set("sid", &track.id);
        }
        true
    }
}

/// Fetches the local model in the background. The answer is `Msg::ModelDone`.
pub fn fetch_model(tx: &Sender<Msg>) -> Arc<AtomicBool> {
    let stop = Arc::new(AtomicBool::new(false));
    let (flag, tx) = (stop.clone(), tx.clone());
    std::thread::spawn(move || {
        let address = store::address("KPLAYER_MODEL_URL", model::ADDRESS);
        let result = model::download(&address, &store::model_dir(), &flag, |percent| {
            let _ = tx.send(Msg::ModelProgress(percent));
        });
        if !flag.load(Ordering::Relaxed) {
            let _ = tx.send(Msg::ModelDone(result));
        }
    });
    stop
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(language: &str, codec: &str, selected: bool) -> Track {
        Track { language: language.into(), codec: codec.into(), selected, ..Default::default() }
    }

    #[test]
    fn chooses_what_to_translate() {
        let all = [
            track("ell", "subrip", true),
            track("eng", "hdmv_pgs_subtitle", false),
            track("fre", "ass", false),
            track("eng", "subrip", false),
            track("eng", "subrip", false),
        ];
        assert_eq!(choose(&all, false), Ok(3));
        assert_eq!(choose(&all[..3], false), Ok(2));
        assert!(choose(&all[..3], true).unwrap_err().contains("αγγλικά"));
        assert!(choose(&all[..2], false).unwrap_err().contains("κειμένου"));
        assert!(choose(&[], false).is_err());
        // What is on screen wins, also when its language is not known.
        assert_eq!(choose(&[track("eng", "ass", false), track("", "subrip", true)], true), Ok(1));
    }
}
