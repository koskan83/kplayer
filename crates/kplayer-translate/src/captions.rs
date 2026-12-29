//! Subtitles of something live: no file to read, only the text that is on screen at each moment.
//! Makes phrases of them that can be translated, and finds each a time to be shown.

use crate::subs::Cue;

/// Captions typed while someone speaks have no end of their own. Quiet for this long ends a phrase.
const PAUSE: u64 = 2_500;
/// The same for subtitles that come whole.
const SHORT_PAUSE: u64 = 700;
/// A phrase without a full stop is cut near this many letters.
const LONG: usize = 90;
/// Texts closer than this may be one text that grows.
const GAP: u64 = 250;
/// How far a late phrase may be put off, so that the one before it can be read.
const PUT_OFF: u64 = 4_000;
/// Nothing is prepared further ahead than this: beyond it, the clock of the station began again.
const AHEAD: u64 = 15_000;
/// Phrases that stay in the file.
const KEPT: usize = 30;

#[derive(Default)]
struct Open {
    text: String,
    start: u64,
    end: Option<u64>,
    /// When it last changed, by the clock.
    changed: u64,
}

/// Follows the text on screen. All times are in milliseconds.
#[derive(Default)]
pub struct Captions {
    lines: Vec<String>,
    /// When the text before went away, by the time of the video.
    gone: Option<u64>,
    end: Option<u64>,
    open: Open,
    /// The text grows word by word.
    grows: bool,
}

/// What `new` says after `old`, if it is the same text further on: lines that left at the top, words that came at the end.
fn grown(old: &[String], new: &[String]) -> Option<String> {
    (0..old.len()).find_map(|gone| {
        let rest = &old[gone..];
        let (last, whole) = rest.split_last()?;
        let same = new.len() >= rest.len() && whole == &new[..whole.len()];
        let more = same.then(|| new[whole.len()].strip_prefix(last.as_str())).flatten()?;
        let after = new[rest.len()..].iter().map(|l| format!(" {l}"));
        Some(std::iter::once(more.to_string()).chain(after).collect())
    })
}

/// Where the last whole sentence ends, or a phrase that has become too long.
fn cut(text: &str) -> Option<usize> {
    let ends = text.char_indices().filter(|(i, c)| {
        let after = &text[i + c.len_utf8()..];
        // "3." may be the beginning of "3.5".
        let number = after.is_empty() && *c == '.' && text[..*i].ends_with(|c: char| c.is_ascii_digit());
        ".!?…;".contains(*c) && !number && (after.is_empty() || after.starts_with(' '))
    });
    if let Some((i, c)) = ends.last() {
        return Some(i + c.len_utf8());
    }
    if text.chars().count() < LONG {
        return None;
    }
    // The last word may not be whole yet.
    let comma = text.rfind(", ").filter(|i| *i > text.len() / 3).map(|i| i + 1);
    comma.or_else(|| text.rfind(' ')).filter(|i| *i > 0)
}

impl Captions {
    fn close(&mut self, end: Option<u64>, out: &mut Vec<Cue>) {
        let open = std::mem::take(&mut self.open);
        // ">>" is how captions say that someone else speaks.
        let text = open.text.trim().replace(">>>", ">>").replace(">> ", "- ").replace(">>", "- ");
        if text.chars().any(char::is_alphanumeric) {
            let end = open.end.or(end).unwrap_or(open.start).max(open.start);
            out.push(Cue { start: open.start, end, text, ..Default::default() });
        }
    }

    /// `text` is on screen from `start` to `end`, when that is known. `clock` only ever grows. Gives the phrases that are ready.
    pub fn see(&mut self, text: &str, start: u64, end: Option<u64>, clock: u64) -> Vec<Cue> {
        let mut out = Vec::new();
        let lines: Vec<String> =
            text.lines().map(|l| l.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|l| !l.is_empty()).collect();
        if lines.is_empty() {
            if !self.lines.is_empty() && self.gone.is_none() {
                self.gone = Some(self.end.unwrap_or(start));
                if !self.grows {
                    self.close(None, &mut out);
                }
            }
        } else if lines != self.lines || self.gone.is_some() {
            let near = self.gone.is_none_or(|gone| start <= gone + GAP);
            let more = grown(&self.lines, &lines).filter(|_| near);
            if let Some(more) = more {
                if !more.is_empty() {
                    self.grows = true;
                    if self.open.text.is_empty() {
                        self.open.start = start;
                    }
                    self.open.text.push_str(&more);
                    self.open.end = end;
                    self.open.changed = clock;
                    if let Some(at) = cut(&self.open.text) {
                        let rest = self.open.text.split_off(at);
                        self.close(Some(start), &mut out);
                        self.open = Open { text: rest.trim_start().into(), start, end, changed: clock };
                    }
                }
            } else {
                self.close(Some(start), &mut out);
                self.grows = false;
                // Two texts may be on screen for a moment, or the last line is written anew.
                let fresh = lines.iter().filter(|l| !near || !self.lines.contains(l));
                let text = fresh.map(String::as_str).collect::<Vec<_>>().join("\n");
                self.open = Open { text, start, end, changed: clock };
            }
            (self.lines, self.end, self.gone) = (lines, end, None);
        }
        let pause = if self.grows || self.open.end.is_none() { PAUSE } else { SHORT_PAUSE };
        if !self.open.text.is_empty() && clock >= self.open.changed + pause {
            self.close(None, &mut out);
        }
        out
    }
}

fn reading(text: &str) -> u64 {
    (text.chars().count() as u64 * 65).clamp(1_500, 7_000)
}

/// Finds the time for a translated phrase and adds it after the others. `position`: where the video is.
pub fn place(shown: &mut Vec<Cue>, mut cue: Cue, position: u64) {
    // The time of a broadcast can jump; what is far away was meant for now.
    if cue.start + 60_000 < position || cue.start > position + 60_000 {
        (cue.start, cue.end) = (position, position);
    }
    let on_time = cue.start.max(position);
    if let Some(last) = shown.last_mut() {
        if last.start > position + AHEAD {
            shown.clear();
        } else {
            let read = last.start + reading(&last.text) * 6 / 10;
            // On time, its own time is the best.
            let late = cue.start < position || last.end > cue.end;
            cue.start = if late { on_time.max(read).min(on_time + PUT_OFF) } else { on_time }.max(last.start + 1);
            last.end = last.end.min(cue.start);
        }
    }
    cue.start = cue.start.max(on_time);
    cue.end = cue.end.max(cue.start + reading(&cue.text));
    shown.push(cue);
    let old = shown.len().saturating_sub(KEPT);
    shown.drain(..old);
}

/// Small models only know words in capitals as names.
pub fn without_capitals(text: &str) -> String {
    if text.chars().any(char::is_lowercase) {
        return text.into();
    }
    let mut begins = true;
    let mut out = String::new();
    for c in text.chars() {
        if c.is_alphabetic() && begins {
            out.push(c);
            begins = false;
        } else {
            out.extend(c.to_lowercase());
        }
        begins |= ".!?".contains(c);
    }
    out.split(' ').map(|w| if w == "i" || w.starts_with("i'") { w.replacen('i', "I", 1) } else { w.into() }).collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(cues: &[Cue]) -> Vec<&str> {
        cues.iter().map(|c| c.text.as_str()).collect()
    }

    /// Each text 200 ms after the one before, then silence.
    fn typed(all: &[&str]) -> Vec<Cue> {
        let mut captions = Captions::default();
        let mut out = Vec::new();
        for (i, text) in all.iter().enumerate() {
            let now = i as u64 * 200;
            out.extend(captions.see(text, now, None, now));
        }
        out.extend(captions.see(all[all.len() - 1], 0, None, 60_000));
        out
    }

    #[test]
    fn joins_words_that_come_one_by_one() {
        let cues = typed(&[
            "TH",
            "THIS TOWN'S",
            "THIS TOWN'S GOING TO BE",
            "THIS TOWN'S GOING TO BE \nSHOC",
            "SHOCKED?",
            "SHOCKED? \n>> ABSOLUTEL",
            ">> ABSOLUTELY. \n>>",
            ">> ABSOLUTELY. \n>> WHEN YO",
            ">> ABSOLUTELY. \n>> WHEN YOU'RE",
        ]);
        assert_eq!(texts(&cues), ["THIS TOWN'S GOING TO BE SHOCKED?", "- ABSOLUTELY.", "- WHEN YOU'RE"]);
        assert_eq!((cues[0].start, cues[1].start), (0, 1000));
    }

    #[test]
    fn cuts_long_phrases_between_words() {
        let words: Vec<String> = (0..60).map(|i| format!("word{i}")).collect();
        let grown: Vec<String> = (1..=60).map(|n| words[..n].join(" ")).collect();
        let cues = typed(&grown.iter().map(String::as_str).collect::<Vec<_>>());
        assert!(cues.len() > 3 && cues.iter().all(|c| c.text.chars().count() <= LONG + 8));
        assert_eq!(texts(&cues).join(" "), words.join(" "));
    }

    #[test]
    fn whole_subtitles_keep_their_times() {
        let mut captions = Captions::default();
        let mut out = captions.see("And my\nDad.", 5000, Some(6500), 0);
        assert!(out.is_empty());
        out.extend(captions.see("And my\nDad.", 5000, Some(6500), 100));
        out.extend(captions.see("", 0, None, 200));
        out.extend(captions.see("Yes.", 9000, Some(9500), 300));
        out.extend(captions.see("", 0, None, 400));
        // Said again.
        out.extend(captions.see("Yes.", 12_000, Some(12_500), 500));
        out.extend(captions.see("Yes.", 12_000, Some(12_500), 1300));
        assert_eq!(texts(&out), ["And my\nDad.", "Yes.", "Yes."]);
        assert_eq!((out[0].start, out[0].end, out[2].start), (5000, 6500, 12_000));
    }

    #[test]
    fn a_line_that_stays_is_not_said_twice() {
        let mut captions = Captions::default();
        captions.see("The business of milking\nis, by its nature,", 0, Some(500), 0);
        let mut out = captions.see("The business of milking\npretty close.", 600, Some(900), 600);
        out.extend(captions.see("pretty close.", 900, Some(1900), 900));
        out.extend(captions.see("", 1900, None, 1900));
        assert_eq!(texts(&out), ["The business of milking\nis, by its nature,", "pretty close."]);
    }

    #[test]
    fn late_phrases_wait_for_each_other() {
        let cue = |start: u64, end: u64, text: &str| Cue { start, end, text: text.into(), ..Default::default() };
        let mut shown = Vec::new();
        // Early enough: at its own time.
        place(&mut shown, cue(10_000, 12_000, "Καλησπέρα σας"), 5_000);
        place(&mut shown, cue(12_000, 14_000, "από την Αθήνα"), 5_000);
        assert_eq!(shown.iter().map(|c| (c.start, c.end)).collect::<Vec<_>>(), [(10_000, 12_000), (12_000, 14_000)]);
        // Late, two together: one after the other.
        place(&mut shown, cue(15_000, 15_000, "πρώτο"), 20_000);
        place(&mut shown, cue(16_000, 16_000, "δεύτερο"), 20_000);
        assert_eq!((shown[2].start, shown[2].end, shown[3].start), (20_000, 20_900, 20_900));
        // The clock of the station began again.
        place(&mut shown, cue(900_000, 900_000, "άλλο"), 1_000);
        assert!(shown.last().unwrap().start < 6_000 || shown.len() == 1);
    }

    #[test]
    fn capitals_become_small() {
        assert_eq!(without_capitals("HE LEFT. I THINK I'M FINE"), "He left. I think I'm fine");
        assert_eq!(without_capitals("NASA is here"), "NASA is here");
    }
}
