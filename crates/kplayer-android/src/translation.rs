//! Greek subtitles made while the video plays. The same as on the desktop, except that Kotlin asks
//! for news and hands the file to mpv.

use crate::sources::Client;
use kplayer_translate::{Cue, Gemini, Job, Problem, Update, cache_name, gemini, mkv, save, subs};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// mpv has to read the file again for new lines. That is done shortly before they are needed.
const AHEAD_MS: u64 = 20_000;
const AT_LEAST_EVERY: Duration = Duration::from_secs(30);
const AT_MOST_EVERY: Duration = Duration::from_secs(3);

/// Where the text of a subtitle can be read.
pub enum Source {
    Server(Client, String),
    File(PathBuf),
    /// The file, and which of its subtitle tracks.
    Mkv(PathBuf, usize),
    /// The same, for a file that is open already.
    #[cfg(unix)]
    Open(std::fs::File, usize),
    /// The same, for a file that is read from its server.
    RemoteMkv(Client, String, usize),
}

impl Source {
    fn read(&self, stop: &AtomicBool) -> Result<Vec<Cue>, String> {
        let bytes = match self {
            Source::Server(client, url) => client.subtitle(url).map_err(|e| format!("Δεν ήρθαν οι υπότιτλοι από τον server: {e}"))?,
            Source::File(path) => std::fs::read(path).map_err(|e| format!("Δεν διαβάστηκαν οι υπότιτλοι: {e}"))?,
            Source::Mkv(path, nth) => return mkv::read(path, *nth, stop),
            #[cfg(unix)]
            Source::Open(file, nth) => return mkv::read_from(std::io::BufReader::with_capacity(1 << 20, file), *nth, stop),
            Source::RemoteMkv(client, url, nth) => {
                let file = client.open(url).map_err(|e| format!("Δεν διαβάστηκε το βίντεο από τον server: {e}"))?;
                return mkv::read_from(file, *nth, stop);
            }
        };
        Ok(subs::parse(&subs::decode(&bytes)))
    }
}

#[derive(Default)]
struct Shared {
    cues: Arc<Vec<Cue>>,
    /// The translated file that mpv shows.
    file: PathBuf,
    done: HashMap<usize, String>,
    /// Lines that mpv has not seen yet.
    fresh: HashSet<usize>,
    written: Option<Instant>,
    waiting: bool,
    finished: bool,
    error: Option<String>,
}

pub struct Translation {
    stop: Arc<AtomicBool>,
    position: Arc<AtomicU64>,
    shared: Arc<Mutex<Shared>>,
}

impl Drop for Translation {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Shared {
    fn update(&mut self, update: Update) {
        self.waiting = matches!(update, Update::Waiting(_));
        match update {
            Update::Lines(lines) => {
                self.fresh.extend(lines.iter().map(|(i, _)| *i));
                self.done.extend(lines);
            }
            Update::Waiting(_) => {}
            Update::Done => self.finished = true,
            Update::Failed(text) => (self.finished, self.error) = (true, Some(text)),
        }
    }

    fn status(&self) -> String {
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
}

impl Translation {
    /// `address` is where Gemini is.
    pub fn start(source: Source, position: f64, address: Option<&str>, model: &str, key: &str, cache: PathBuf) -> Self {
        let this = Self {
            stop: Arc::default(),
            position: Arc::new(AtomicU64::new((position.max(0.0) * 1000.0) as u64)),
            shared: Arc::default(),
        };
        let (stop, position, shared) = (this.stop.clone(), this.position.clone(), this.shared.clone());
        let engine = Gemini::new(address.unwrap_or(gemini::ADDRESS), model, key);
        std::thread::spawn(move || {
            let send = |update| shared.lock().unwrap().update(update);
            let cues = match source.read(&stop) {
                Ok(cues) if cues.is_empty() => return send(Update::Failed("Οι υπότιτλοι δεν έχουν κείμενο που να διαβάζεται.".into())),
                Ok(cues) => Arc::new(cues),
                Err(e) => return send(Update::Failed(e)),
            };
            {
                let mut shared = shared.lock().unwrap();
                shared.file = cache.join(cache_name(&cues, "gemini")).with_extension("srt");
                shared.cues = cues.clone();
            }
            Job { cues, cache, position, stop }.run("gemini", || Ok::<_, Problem>(engine), send);
        });
        this
    }

    /// What to show, and whether mpv has to read the file (again). `may_write` is false while
    /// another subtitle is on, as reading a track again also switches to it.
    pub fn poll(&self, position: f64, may_write: bool) -> Value {
        let position = (position.max(0.0) * 1000.0) as u64;
        self.position.store(position, Ordering::Relaxed);
        let mut shared = self.shared.lock().unwrap();
        let mut reload = may_write && shared.due(position);
        if reload {
            if let Err(e) = shared.write() {
                (shared.error, reload) = (Some(format!("Δεν γράφτηκε η μετάφραση: {e}")), false);
            }
        }
        json!({
            "status": shared.status(), "error": shared.error, "finished": shared.finished,
            "file": shared.file.to_string_lossy(), "reload": reload,
        })
    }
}
