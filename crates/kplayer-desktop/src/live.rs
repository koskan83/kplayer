//! Greek subtitles for a channel. mpv reads its subtitles a second time, unseen and some seconds early
//! where the broadcast allows it, so that the translation is there when the words are spoken.

use crate::store;
use crate::translation::{With, choose, path_text, tracks};
use kplayer_mpv::Mpv;
use kplayer_translate::captions::{Captions, place, without_capitals};
use kplayer_translate::{Cue, Engine, Gemini, Local, Problem, gemini, save, subs};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

/// How much earlier the original is read. Channels send at least this much ahead.
const LEAD: f64 = 10.0;
/// Free keys of Gemini allow about ten questions a minute. What comes in between is asked together.
const BETWEEN: Duration = Duration::from_secs(6);
/// Captions inside the picture cannot be read early, so waiting costs more there.
const BETWEEN_LATE: Duration = Duration::from_secs(4);
/// Earlier phrases kept for the context.
const BEFORE: usize = 6;
/// What is this late is left out.
const TOO_LATE: u64 = 15_000;
/// mpv reads the file again for new phrases, and not more often than this.
const AT_MOST_EVERY: Duration = Duration::from_secs(1);
/// New phrases can wait together until the first is this near, in milliseconds.
const SOON: u64 = 2_500;
const SILENT_AFTER: Duration = Duration::from_secs(45);
/// Closed captions, which are inside the picture.
const IN_PICTURE: &str = "eia_608";

type Answer = Result<Vec<Cue>, String>;

pub struct Live {
    pub with: With,
    /// The number that mpv has given to the original.
    original: String,
    captions: Captions,
    began: Instant,
    /// The last time there was something to read.
    heard: Option<Instant>,
    /// Where the video is now, in milliseconds.
    position: Arc<AtomicU64>,
    stop: Arc<AtomicBool>,
    phrases: Sender<Cue>,
    answers: Receiver<Answer>,
    shown: Vec<Cue>,
    /// When the first phrase that mpv has not seen begins.
    fresh: Option<u64>,
    written: Option<Instant>,
    file: PathBuf,
}

impl Drop for Live {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn milliseconds(seconds: f64) -> u64 {
    (seconds.max(0.0) * 1000.0) as u64
}

fn engine(with: &With) -> Result<Box<dyn Engine>, Problem> {
    Ok(match with {
        With::Local => Box::new(Local::load(&store::model_dir())?),
        With::Gemini { model, key } => Box::new(Gemini::new(&store::address("KPLAYER_GEMINI_URL", gemini::ADDRESS), model, key)),
    })
}

/// Translates what comes until there is no more. `between`: the least time from one question to the next.
fn work(
    load: impl FnOnce() -> Result<Box<dyn Engine>, Problem>, between: Duration, position: &AtomicU64, stop: &AtomicBool,
    phrases: &Receiver<Cue>, answers: &Sender<Answer>,
) {
    let mut engine = match load() {
        Ok(engine) => engine,
        Err(Problem::Stop(text)) => return drop(answers.send(Err(text))),
        Err(_) => return,
    };
    // The first ones are only there for the context.
    let mut cues: Vec<Cue> = Vec::new();
    let mut known = 0;
    let mut next = Instant::now();
    while !stop.load(Ordering::Relaxed) {
        match phrases.recv_timeout(Duration::from_millis(100)) {
            Ok(cue) => cues.push(cue),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        cues.extend(phrases.try_iter());
        if cues.len() == known || Instant::now() < next {
            continue;
        }
        let now = position.load(Ordering::Relaxed);
        let mut at = 0;
        cues.retain(|c| {
            at += 1;
            at <= known || c.end + TOO_LATE > now
        });
        let wanted: Vec<usize> = (known..cues.len()).collect();
        if wanted.is_empty() {
            continue;
        }
        next = Instant::now() + between;
        match engine.translate(&cues, &wanted) {
            Ok(lines) => {
                let done = lines.into_iter().map(|(i, text)| Cue { text, ..cues[i].clone() }).collect();
                if answers.send(Ok(done)).is_err() {
                    return;
                }
                cues.drain(..cues.len().saturating_sub(BEFORE));
                known = cues.len();
            }
            // Tried again, without what has become too old by then.
            Err(Problem::Wait(time)) => next = Instant::now() + time,
            Err(Problem::Offline) => next = Instant::now() + between.max(BETWEEN),
            Err(Problem::Stop(text)) => return drop(answers.send(Err(text))),
        }
    }
}

impl Live {
    pub fn start(mpv: &Mpv, with: With) -> Result<Self, String> {
        let mut tracks = tracks(mpv);
        // An earlier translation of this channel.
        tracks.retain(|t| t.file.is_empty());
        // The place for closed captions is there also when none come.
        if tracks.iter().any(|t| t.codec != IN_PICTURE) {
            tracks.retain(|t| t.codec != IN_PICTURE || t.selected);
        }
        let none = "Το κανάλι δεν στέλνει υπότιτλους για μετάφραση.";
        if tracks.is_empty() {
            return Err(none.into());
        }
        let chosen = &tracks[choose(&tracks, with == With::Local)?];
        let in_picture = chosen.codec == IN_PICTURE;
        let delay = if in_picture { 0.0 } else { -LEAD };
        let settings = [
            // mpv does not read the same subtitle twice. It is back on screen when this ends.
            ("sid", "no"),
            ("secondary-sub-visibility", "no"),
            ("secondary-sub-delay", &delay.to_string()),
            ("secondary-sid", &chosen.id),
        ];
        for (name, value) in settings {
            mpv.set(name, value).map_err(|e| e.to_string())?;
        }
        let (phrases, to_translate) = channel();
        let (done, answers) = channel();
        let (position, stop) = (Arc::<AtomicU64>::default(), Arc::<AtomicBool>::default());
        let between = match (&with, in_picture) {
            (With::Local, _) => Duration::ZERO,
            (_, true) => BETWEEN_LATE,
            _ => BETWEEN,
        };
        let (at, ended, by) = (position.clone(), stop.clone(), with.clone());
        std::thread::spawn(move || work(|| engine(&by), between, &at, &ended, &to_translate, &done));
        Ok(Self {
            with,
            original: chosen.id.clone(),
            captions: Captions::default(),
            began: Instant::now(),
            heard: None,
            position,
            stop,
            phrases,
            answers,
            shown: Vec::new(),
            fresh: None,
            written: None,
            file: store::data_dir().join("translations").join("live.srt"),
        })
    }

    pub fn status(&self) -> &'static str {
        match self.heard {
            Some(heard) if heard.elapsed() < SILENT_AFTER => "Ζωντανή μετάφραση στα ελληνικά",
            None if self.began.elapsed() < SILENT_AFTER => "Ζωντανή μετάφραση: περιμένει τους υπότιτλους του καναλιού…",
            _ => "Το κανάλι δεν στέλνει υπότιτλους αυτή την ώρα",
        }
    }

    /// Reads what the channel says and shows what has been translated. An error ends it.
    pub fn watch(&mut self, mpv: &Mpv) -> Result<(), String> {
        let position = milliseconds(mpv.get_f64("time-pos").unwrap_or(0.0));
        self.position.store(position, Ordering::Relaxed);
        let path = path_text(&self.file);
        let track = tracks(mpv).into_iter().find(|t| !t.file.is_empty() && path_text(t.file.as_ref()) == path);
        // The user has chosen other subtitles, or none.
        let left = self.written.is_some() && track.as_ref().is_none_or(|t| !t.selected);
        if left || mpv.get_string("secondary-sid").as_deref() != Some(&self.original) {
            let _ = mpv.set("secondary-sid", "no");
            return Err(String::new());
        }
        self.read(mpv, position);
        while let Ok(answer) = self.answers.try_recv() {
            let cues = answer.inspect_err(|_| self.give_back(mpv))?;
            for cue in cues {
                place(&mut self.shown, cue, position);
                let start = self.shown.last().map_or(position, |c| c.start);
                self.fresh = Some(self.fresh.map_or(start, |f| f.min(start)));
            }
        }
        let due = self.fresh.is_some_and(|start| start <= position + SOON);
        if due && self.written.is_none_or(|w| w.elapsed() >= AT_MOST_EVERY) {
            self.write(mpv, track.map(|t| t.id), &path).inspect_err(|_| self.give_back(mpv))?;
        }
        Ok(())
    }

    fn read(&mut self, mpv: &Mpv, position: u64) {
        let text = mpv.get_string("secondary-sub-text").unwrap_or_default();
        if !text.trim().is_empty() {
            self.heard = Some(Instant::now());
        }
        let start = mpv.get_f64("secondary-sub-start").map_or(position, milliseconds);
        // Captions that are typed as someone speaks say that they end in some weeks.
        let end = mpv.get_f64("secondary-sub-end").map(milliseconds).filter(|e| *e < start + 60_000);
        for mut cue in self.captions.see(&text, start, end, self.began.elapsed().as_millis() as u64) {
            if self.with == With::Local {
                cue.text = without_capitals(&cue.text);
            }
            let _ = self.phrases.send(cue);
        }
    }

    fn write(&mut self, mpv: &Mpv, track: Option<String>, path: &str) -> Result<(), String> {
        save(&self.file, subs::write(&self.shown, |_| None).as_bytes()).map_err(|e| e.to_string())?;
        let result = match &track {
            Some(id) => mpv.command(&["sub-reload", id]),
            None => mpv.command(&["sub-add", path, "select", self.with.title(), "el"]),
        };
        result.map_err(|e| e.to_string())?;
        self.fresh = None;
        self.written = Some(Instant::now());
        Ok(())
    }

    /// The original on screen again.
    fn give_back(&self, mpv: &Mpv) {
        let _ = mpv.set("secondary-sid", "no");
        let _ = mpv.set("sid", &self.original);
    }

    /// The user wants no more of it.
    pub fn end(self, mpv: &Mpv) {
        self.give_back(mpv);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Echo(Vec<Problem>);

    impl Engine for Echo {
        fn together(&self, _: bool) -> usize {
            1
        }

        fn translate(&mut self, cues: &[Cue], wanted: &[usize]) -> Result<Vec<(usize, String)>, Problem> {
            match self.0.pop() {
                Some(problem) => Err(problem),
                None => Ok(wanted.iter().map(|i| (*i, format!("{}/{}", cues[*i].text, cues.len()))).collect()),
            }
        }
    }

    fn cue(text: &str, start: u64) -> Cue {
        Cue { start, end: start + 1000, text: text.into(), ..Default::default() }
    }

    fn run(problems: Vec<Problem>, position: u64, cues: &[Cue]) -> Vec<Answer> {
        let (phrases, to_translate) = channel();
        let (done, answers) = channel();
        let (position, stop) = (AtomicU64::new(position), AtomicBool::new(false));
        cues.iter().for_each(|c| phrases.send(c.clone()).unwrap());
        std::thread::scope(|s| {
            let (position, stopped) = (&position, &stop);
            s.spawn(move || work(|| Ok(Box::new(Echo(problems)) as _), Duration::ZERO, position, stopped, &to_translate, &done));
            let first = answers.recv_timeout(Duration::from_secs(5)).unwrap();
            let mut all = vec![first];
            if all[0].is_ok() {
                phrases.send(cue("later", 30_000)).unwrap();
                all.push(answers.recv_timeout(Duration::from_secs(5)).unwrap());
            }
            stop.store(true, Ordering::Relaxed);
            all
        })
    }

    #[test]
    fn translates_together_and_keeps_the_context() {
        let all = run(vec![Problem::Wait(Duration::ZERO)], 30_000, &[cue("old", 1000), cue("a", 29_000), cue("b", 30_000)]);
        let texts: Vec<Vec<String>> = all.into_iter().map(|a| a.unwrap().into_iter().map(|c| c.text).collect()).collect();
        // What was over long ago is left out, and what was translated stays as context.
        assert_eq!(texts, [vec!["a/2", "b/2"], vec!["later/3"]]);
    }

    #[test]
    fn says_why_it_ends() {
        assert_eq!(run(vec![Problem::Stop("όχι".into())], 0, &[cue("a", 0)]), [Err("όχι".to_string())]);
    }
}
