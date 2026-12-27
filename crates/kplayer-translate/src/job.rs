//! Goes through a whole subtitle, beginning with what is about to be shown.

use crate::subs::Cue;
use crate::units::ends_sentence;
use crate::{Engine, Problem};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// Lines that come back empty are asked again in smaller groups, then left as they are.
const RETRY_TOGETHER: [usize; 2] = [20, 5];
/// Failures in a row before giving up.
const PATIENCE: u32 = 5;

#[derive(Debug, Clone, PartialEq)]
pub enum Update {
    Lines(Vec<(usize, String)>),
    /// The service asked for a pause.
    Waiting(Duration),
    /// Everything has been tried.
    Done,
    Failed(String),
}

pub struct Job {
    pub cues: Arc<Vec<Cue>>,
    /// Folder for finished translations.
    pub cache: PathBuf,
    /// Where the video is now, in milliseconds.
    pub position: Arc<AtomicU64>,
    pub stop: Arc<AtomicBool>,
}

/// FNV-1a: the same text has to give the same name in every version of the program.
fn fingerprint(cues: &[Cue]) -> u64 {
    let bytes = cues.iter().flat_map(|c| c.text.bytes().chain([0]).chain(c.start.to_le_bytes()));
    bytes.fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3))
}

/// The name of everything stored for this subtitle and engine, without an extension.
pub fn cache_name(cues: &[Cue], engine: &str) -> String {
    format!("{:016x}-{engine}", fingerprint(cues))
}

fn load(file: &Path) -> BTreeMap<usize, String> {
    std::fs::read(file).ok().and_then(|text| serde_json::from_slice(&text).ok()).unwrap_or_default()
}

/// Replaces the file as a whole, so that a crash cannot leave half of one.
pub fn save(file: &Path, content: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let part = file.with_extension("part");
    let mut out = std::fs::File::create(&part)?;
    out.write_all(content)?;
    // Otherwise, after a power cut, the new name may lead to an empty file.
    out.sync_all()?;
    drop(out);
    std::fs::rename(part, file)
}

/// The next lines to translate: from the current position to the end, then what was skipped.
fn pick(cues: &[Cue], tries: &[Option<usize>], position: u64, together: usize) -> Vec<usize> {
    let Some(level) = tries.iter().flatten().min().copied() else { return Vec::new() };
    let open: Vec<usize> = (0..cues.len()).filter(|i| tries[*i] == Some(level)).collect();
    let together = if level == 0 { together } else { RETRY_TOGETHER[level - 1] };
    let from = open.iter().position(|i| cues[*i].end >= position).unwrap_or(0);
    let mut to = (from + together).min(open.len());
    // Not in the middle of a sentence, if it ends soon.
    for _ in 0..2 {
        if to < open.len() && open[to] == open[to - 1] + 1 && !ends_sentence(&cues[open[to - 1]].text) {
            to += 1;
        }
    }
    open[from..to].to_vec()
}

impl Job {
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    fn sleep(&self, time: Duration) {
        let end = Instant::now() + time;
        while !self.stopped() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// `name` keeps the results of the engines apart. The engine is only made when something is missing from the cache.
    pub fn run<E: Engine>(&self, name: &str, engine: impl FnOnce() -> Result<E, Problem>, mut send: impl FnMut(Update)) {
        let file = self.cache.join(cache_name(&self.cues, name)).with_extension("json");
        let mut done = load(&file);
        done.retain(|i, _| *i < self.cues.len());
        // How often each line was tried; `None` when nothing is left to do for it.
        let mut tries: Vec<Option<usize>> = self
            .cues
            .iter()
            .enumerate()
            .map(|(i, c)| (!done.contains_key(&i) && c.text.chars().any(char::is_alphabetic)).then_some(0))
            .collect();
        if !done.is_empty() {
            send(Update::Lines(done.clone().into_iter().collect()));
        }
        if tries.iter().all(Option::is_none) {
            return send(Update::Done);
        }
        let mut engine = match engine() {
            Ok(engine) => engine,
            Err(Problem::Stop(text)) => return send(Update::Failed(text)),
            Err(_) => return send(Update::Failed("Η μετάφραση δεν ξεκίνησε.".into())),
        };
        let (mut first, mut failures) = (true, 0);
        while !self.stopped() {
            let wanted = pick(&self.cues, &tries, self.position.load(Ordering::Relaxed), engine.together(first));
            if wanted.is_empty() {
                return send(Update::Done);
            }
            let problem = match engine.translate(&self.cues, &wanted) {
                Ok(found) => {
                    (first, failures) = (false, 0);
                    for i in &wanted {
                        tries[*i] = tries[*i].map(|n| n + 1).filter(|n| *n <= RETRY_TOGETHER.len());
                    }
                    for (i, text) in &found {
                        tries[*i] = None;
                        done.insert(*i, text.clone());
                    }
                    if let Err(e) = serde_json::to_vec(&done).map_err(Into::into).and_then(|t| save(&file, &t)) {
                        eprintln!("translation not saved: {e}");
                    }
                    if !self.stopped() && !found.is_empty() {
                        send(Update::Lines(found));
                    }
                    continue;
                }
                Err(problem) => problem,
            };
            failures += 1;
            match problem {
                Problem::Stop(text) => return send(Update::Failed(text)),
                Problem::Offline if failures >= PATIENCE => return send(Update::Failed("Δεν υπάρχει σύνδεση με το Gemini.".into())),
                Problem::Wait(_) if failures >= PATIENCE => return send(Update::Failed("Το Gemini δεν απαντάει τώρα. Δοκίμασε αργότερα.".into())),
                Problem::Offline => self.sleep(Duration::from_secs(2 * u64::from(failures))),
                Problem::Wait(time) => {
                    send(Update::Waiting(time));
                    self.sleep(time);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cues(n: usize) -> Vec<Cue> {
        (0..n).map(|i| Cue { start: i as u64 * 1000, end: i as u64 * 1000 + 900, text: format!("Line {i}."), ..Default::default() }).collect()
    }

    /// Leaves out the lines that it is told to, and fails as often as it is told to.
    struct Fake {
        never: Vec<usize>,
        failures: Vec<Problem>,
        asked: Vec<Vec<usize>>,
    }

    impl Engine for &mut Fake {
        fn together(&self, first: bool) -> usize {
            if first { 2 } else { 4 }
        }
        fn translate(&mut self, _: &[Cue], wanted: &[usize]) -> Result<Vec<(usize, String)>, Problem> {
            if let Some(problem) = self.failures.pop() {
                return Err(problem);
            }
            self.asked.push(wanted.to_vec());
            Ok(wanted.iter().filter(|i| !self.never.contains(i)).map(|i| (*i, format!("Γραμμή {i}"))).collect())
        }
    }

    fn run(dir: &str, fake: &mut Fake, position: u64) -> Vec<Update> {
        let cache = std::env::temp_dir().join(format!("kplayer-job-{dir}-{}", std::process::id()));
        let job = Job { cues: Arc::new(cues(8)), cache, position: Arc::new(position.into()), stop: Arc::default() };
        let mut updates = Vec::new();
        job.run("fake", || Ok(fake), |u| updates.push(u));
        updates
    }

    fn clean(dir: &str) {
        let _ = std::fs::remove_dir_all(std::env::temp_dir().join(format!("kplayer-job-{dir}-{}", std::process::id())));
    }

    #[test]
    fn starts_where_the_video_is_and_remembers() {
        let mut fake = Fake { never: vec![], failures: vec![], asked: vec![] };
        let updates = run("order", &mut fake, 5500);
        assert_eq!(fake.asked, [vec![5, 6], vec![7], vec![0, 1, 2, 3], vec![4]]);
        assert_eq!(updates.last(), Some(&Update::Done));
        // The second time nothing has to be asked.
        let mut again = Fake { never: vec![], failures: vec![Problem::Stop("no".into())], asked: vec![] };
        let updates = run("order", &mut again, 0);
        clean("order");
        assert!(matches!(&updates[..], [Update::Lines(l), Update::Done] if l.len() == 8));
    }

    #[test]
    fn gives_up_on_lines_that_never_come() {
        let mut fake = Fake { never: vec![1, 6], failures: vec![], asked: vec![] };
        let updates = run("never", &mut fake, 0);
        clean("never");
        assert_eq!(fake.asked[2..], [vec![6, 7], vec![1, 6], vec![1, 6]]);
        assert_eq!(updates.last(), Some(&Update::Done));
    }

    #[test]
    fn waits_and_stops() {
        let short = Duration::from_millis(1);
        let mut fake = Fake { never: vec![], failures: vec![Problem::Stop("τέλος".into()), Problem::Wait(short)], asked: vec![] };
        assert_eq!(run("wait", &mut fake, 0), [Update::Waiting(short), Update::Failed("τέλος".into())]);
        fake.failures = vec![Problem::Wait(short); 9];
        assert!(matches!(run("wait", &mut fake, 0).last(), Some(Update::Failed(_))));
        clean("wait");
    }
}
