//! The local model translates one sentence at a time, while subtitles cut sentences in pieces
//! and put two people in one box. This turns cues into sentences, and the answers back into cues.

use crate::subs::Cue;

/// Longest pause inside a sentence, in milliseconds.
const PAUSE: u64 = 1500;
const MOST_CUES: usize = 3;
/// Characters that fit comfortably in a line.
const LINE: usize = 42;

/// Sentences that belong together.
#[derive(Debug, PartialEq)]
pub struct Unit {
    /// The cues it covers.
    pub cues: Vec<usize>,
    pub sentences: Vec<String>,
    /// Each sentence group is a different speaker, on a line of its own.
    speakers: Option<Vec<usize>>,
    /// Characters of each cue, to share the answer out.
    sizes: Vec<usize>,
    music: bool,
}

pub fn ends_sentence(text: &str) -> bool {
    text.trim_end_matches(['"', '\'', '”', '’', ')', '♪', ' ']).ends_with(['.', '!', '?', '…', ']', ':'])
}

fn split_sentences(text: &str) -> Vec<String> {
    const SHORT: [&str; 11] = ["mr.", "mrs.", "ms.", "dr.", "st.", "vs.", "jr.", "sr.", "prof.", "no.", "lt."];
    let words: Vec<&str> = text.split_whitespace().collect();
    let (mut found, mut from) = (Vec::new(), 0);
    for (i, word) in words.iter().enumerate() {
        let initial = word.len() == 2 && word.ends_with('.');
        let short = initial || SHORT.contains(&word.to_lowercase().as_str());
        let new_start = words
            .get(i + 1)
            .is_none_or(|next| next.trim_start_matches(['"', '\'', '“', '¿', '(', '[']).starts_with(|c: char| c.is_uppercase() || c.is_ascii_digit()));
        if i + 1 == words.len() || !short && new_start && ends_sentence(word) && !word.ends_with(':') {
            found.push(words[from..=i].join(" "));
            from = i + 1;
        }
    }
    found
}

fn has_words(text: &str) -> bool {
    text.chars().any(char::is_alphabetic)
}

/// `wanted` is in order. Cues without words are left out.
pub fn plan(cues: &[Cue], wanted: &[usize]) -> Vec<Unit> {
    let mut units: Vec<Unit> = Vec::new();
    let mut open: Option<(String, Unit)> = None;
    fn close(open: &mut Option<(String, Unit)>, units: &mut Vec<Unit>) {
        if let Some((text, mut unit)) = open.take() {
            unit.sentences = split_sentences(&text);
            units.push(unit);
        }
    }
    for &i in wanted.iter().filter(|i| has_words(&cues[**i].text)) {
        let cue = &cues[i];
        let speaks = |l: &str| l.starts_with(['-', '–', '—']);
        let music = cue.text.contains(['♪', '♫']);
        if cue.text.lines().filter(|l| speaks(l)).count() > 1 {
            close(&mut open, &mut units);
            let mut turns: Vec<String> = Vec::new();
            for line in cue.text.lines() {
                match turns.last_mut() {
                    Some(turn) if !speaks(line) => *turn = format!("{turn} {line}"),
                    _ => turns.push(line.trim_start_matches(['-', '–', '—', ' ']).to_string()),
                }
            }
            let turns: Vec<Vec<String>> = turns.iter().map(|t| split_sentences(t)).collect();
            units.push(Unit {
                cues: vec![i],
                speakers: Some(turns.iter().map(Vec::len).collect()),
                sentences: turns.concat(),
                sizes: vec![1],
                music,
            });
            continue;
        }
        let text = cue.text.replace(['♪', '♫'], " ").split_whitespace().collect::<Vec<_>>().join(" ");
        let text = text.strip_prefix("- ").or(text.strip_prefix('-').filter(|t| t.starts_with(char::is_alphabetic))).unwrap_or(&text).to_string();
        let size = text.chars().count();
        let goes_on = open.as_ref().is_some_and(|(before, unit)| {
            let last = unit.cues[unit.cues.len() - 1];
            last + 1 == i
                && !ends_sentence(before)
                && unit.music == music
                && unit.cues.len() < MOST_CUES
                && cue.start.saturating_sub(cues[last].end) <= PAUSE
                && !speaks(&cue.text)
        });
        if !goes_on {
            close(&mut open, &mut units);
        }
        match &mut open {
            Some((before, unit)) => {
                before.push(' ');
                before.push_str(&text);
                unit.cues.push(i);
                unit.sizes.push(size);
            }
            None => open = Some((text, Unit { cues: vec![i], sentences: vec![], speakers: None, sizes: vec![size], music })),
        }
    }
    close(&mut open, &mut units);
    units
}

/// Breaks a long text in two lines of about the same length.
fn wrap(text: &str) -> String {
    let length = text.chars().count();
    if length <= LINE {
        return text.to_string();
    }
    let places = text.char_indices().enumerate().filter(|(_, (_, c))| *c == ' ');
    match places.min_by_key(|(n, _)| n.abs_diff(length / 2)) {
        Some((_, (at, _))) => format!("{}\n{}", &text[..at], &text[at + 1..]),
        None => text.to_string(),
    }
}

/// Shares words out in proportion to the sizes, ending a part after a comma when one is near.
fn share(text: &str, sizes: &[usize]) -> Vec<String> {
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.len() < sizes.len() {
        // Too short to share: all of it stays up the whole time.
        return vec![text.to_string(); sizes.len()];
    }
    let total: usize = words.iter().map(|w| w.chars().count() + 1).sum();
    let all: usize = sizes.iter().sum::<usize>().max(1);
    let (mut parts, mut from, mut wanted) = (Vec::new(), 0, 0);
    for (n, size) in sizes.iter().enumerate() {
        let left = sizes.len() - n - 1;
        if left == 0 {
            parts.push(words[from..].join(" "));
            break;
        }
        wanted += size * total / all;
        let mut written = words[..from].iter().map(|w| w.chars().count() + 1).sum::<usize>();
        let best = (from + 1..=words.len() - left)
            .min_by_key(|to| {
                written += words[to - 1].chars().count() + 1;
                let bonus = if words[to - 1].ends_with([',', '.', '·', ';', '!']) { 0 } else { 8 };
                written.abs_diff(wanted) + bonus
            })
            .unwrap_or(from + 1);
        parts.push(words[from..best].join(" "));
        from = best;
    }
    parts
}

impl Unit {
    /// `answers` are the translations of its sentences.
    pub fn finish(&self, answers: &[String]) -> Vec<(usize, String)> {
        if let Some(turns) = &self.speakers {
            let mut rest = answers;
            let lines: Vec<String> = turns
                .iter()
                .map(|n| {
                    let (turn, after) = rest.split_at((*n).min(rest.len()));
                    rest = after;
                    format!("- {}", turn.join(" "))
                })
                .collect();
            return vec![(self.cues[0], lines.join("\n"))];
        }
        let parts = share(&answers.join(" "), &self.sizes);
        let dress = |t: String| if self.music { format!("♪ {} ♪", wrap(&t)) } else { wrap(&t) };
        self.cues.iter().copied().zip(parts.into_iter().map(dress)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cues(texts: &[&str]) -> Vec<Cue> {
        let cue = |(i, t): (usize, &&str)| Cue { start: i as u64 * 2000, end: i as u64 * 2000 + 1900, text: t.to_string(), ..Default::default() };
        texts.iter().enumerate().map(cue).collect()
    }

    fn echo(texts: &[&str]) -> Vec<(usize, String)> {
        let cues = cues(texts);
        let all: Vec<usize> = (0..cues.len()).collect();
        plan(&cues, &all).iter().flat_map(|u| u.finish(&u.sentences)).collect()
    }

    #[test]
    fn splits_sentences() {
        assert_eq!(split_sentences("Dr. Who? I am J. Smith. \"Run!\" he said."), ["Dr. Who?", "I am J. Smith.", "\"Run!\" he said."]);
        assert_eq!(split_sentences("Wait... what? 5 men."), ["Wait... what?", "5 men."]);
    }

    #[test]
    fn joins_what_belongs_together() {
        let c = cues(&["I told you", "to leave.", "Go!", "1945", "And then"]);
        let units = plan(&c, &[0, 1, 2, 3, 4]);
        let found: Vec<_> = units.iter().map(|u| (u.cues.clone(), u.sentences.join("|"))).collect();
        assert_eq!(found, [(vec![0, 1], "I told you to leave.".into()), (vec![2], "Go!".into()), (vec![4], "And then".into())]);
        // Not across a gap in what is wanted.
        assert_eq!(plan(&c, &[0, 2]).len(), 2);
    }

    #[test]
    fn gives_every_cue_its_part() {
        let texts = ["I told you", "to leave.", "- Who? Me?\n- Yes,\nyou.", "♪ La la\nla ♪"];
        let expected = ["I told you", "to leave.", "- Who? Me?\n- Yes, you.", "♪ La la la ♪"];
        assert_eq!(echo(&texts), expected.iter().map(|t| t.to_string()).enumerate().collect::<Vec<_>>());
    }

    #[test]
    fn shares_short_answers() {
        assert_eq!(share("Ναι", &[10, 10]), ["Ναι", "Ναι"]);
        assert_eq!(share("ένα δύο", &[100, 1]), ["ένα", "δύο"]);
        assert_eq!(share("ένα δύο, τρία τέσσερα πέντε", &[10, 20]), ["ένα δύο,", "τρία τέσσερα πέντε"]);
    }

    #[test]
    fn wraps_long_lines() {
        let text = "αυτή είναι μια πραγματικά πολύ μεγάλη πρόταση για μία γραμμή";
        assert_eq!(wrap(text).lines().count(), 2);
        assert_eq!(wrap("μικρή"), "μικρή");
    }
}
