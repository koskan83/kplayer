//! Splits text into the word pieces a Marian model knows, and joins them again (SentencePiece, unigram).

use crate::Problem;
use std::collections::HashMap;
use std::path::Path;

const SPACE: char = '\u{2581}';

pub struct Pieces {
    scores: HashMap<String, f32>,
    longest: usize,
    unknown_score: f32,
    ids: HashMap<String, u32>,
    names: Vec<String>,
    unknown: u32,
    pub end: u32,
}

/// The next number of a protobuf message, seven bits at a time.
fn number(data: &[u8], at: &mut usize) -> Option<u64> {
    let mut value = 0;
    for shift in (0..64).step_by(7) {
        let byte = *data.get(*at)?;
        *at += 1;
        value |= u64::from(byte & 0x7f) << shift;
        if byte < 0x80 {
            return Some(value);
        }
    }
    None
}

/// The fields of a protobuf message: number, and content for those that have a length or 4 bytes.
fn fields(data: &[u8]) -> Option<Vec<(u64, &[u8])>> {
    let (mut at, mut found) = (0, Vec::new());
    while at < data.len() {
        let key = number(data, &mut at)?;
        let length = match key & 7 {
            0 => {
                number(data, &mut at)?;
                0
            }
            1 => 8,
            2 => usize::try_from(number(data, &mut at)?).ok()?,
            5 => 4,
            _ => return None,
        };
        let end = at.checked_add(length)?;
        found.push((key >> 3, data.get(at..end)?));
        at = end;
    }
    Some(found)
}

/// Every piece of a SentencePiece model with its score.
fn read_model(data: &[u8]) -> Option<HashMap<String, f32>> {
    let mut scores = HashMap::new();
    for (_, piece) in fields(data)?.into_iter().filter(|(n, _)| *n == 1) {
        let (mut text, mut score) = (None, 0.0);
        for (n, content) in fields(piece)? {
            match n {
                1 => text = std::str::from_utf8(content).ok(),
                2 => score = f32::from_le_bytes(content.try_into().ok()?),
                _ => {}
            }
        }
        scores.insert(text?.to_string(), score);
    }
    Some(scores)
}

/// The model was trained on text with plain punctuation.
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 3);
    for word in text.split_whitespace() {
        out.push(SPACE);
        for c in word.chars() {
            match c {
                '’' | '‘' | '´' | '`' => out.push('\''),
                '“' | '”' | '„' | '«' | '»' => out.push('"'),
                '–' | '—' => out.push('-'),
                '…' => out.push_str("..."),
                '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{feff}' => {}
                c => out.push(c),
            }
        }
    }
    out
}

impl Pieces {
    pub fn load(dir: &Path) -> Result<Self, Problem> {
        let read = |name: &str| std::fs::read(dir.join(name)).map_err(|e| Problem::Stop(format!("{name}: {e}")));
        let bad = || Problem::Stop("Τα αρχεία του μοντέλου είναι χαλασμένα.".into());
        let scores = read_model(&read("source.spm")?).ok_or_else(bad)?;
        let ids: HashMap<String, u32> = serde_json::from_slice(&read("vocab.json")?).map_err(|_| bad())?;
        Self::new(scores, ids).ok_or_else(bad)
    }

    fn new(scores: HashMap<String, f32>, ids: HashMap<String, u32>) -> Option<Self> {
        let mut names = vec![String::new(); ids.values().max().map_or(0, |m| *m as usize + 1)];
        for (name, id) in &ids {
            names[*id as usize] = name.clone();
        }
        Some(Self {
            longest: scores.keys().map(|p| p.chars().count()).max()?,
            // The same penalty as SentencePiece itself.
            unknown_score: scores.values().copied().fold(0.0, f32::min) - 10.0,
            unknown: *ids.get("<unk>")?,
            end: *ids.get("</s>")?,
            scores,
            ids,
            names,
        })
    }

    /// The split with the best total score.
    fn split(&self, text: &str) -> Vec<String> {
        let chars: Vec<char> = text.chars().collect();
        // Best score up to each place, and where the last piece before it begins.
        let mut best = vec![(f32::NEG_INFINITY, 0); chars.len() + 1];
        best[0].0 = 0.0;
        for from in 0..chars.len() {
            let mut piece = String::new();
            for to in from + 1..=chars.len().min(from + self.longest) {
                piece.push(chars[to - 1]);
                let score = match self.scores.get(&piece) {
                    Some(score) => *score,
                    None if to == from + 1 => self.unknown_score,
                    None => continue,
                };
                let total = best[from].0 + score;
                if total > best[to].0 {
                    best[to] = (total, from);
                }
            }
        }
        let (mut pieces, mut to) = (Vec::new(), chars.len());
        while to > 0 {
            let from = best[to].1;
            pieces.push(chars[from..to].iter().collect());
            to = from;
        }
        pieces.reverse();
        pieces
    }

    /// Ends with the end mark.
    pub fn encode(&self, text: &str) -> Vec<u32> {
        let id = |p: &String| self.ids.get(p).copied().unwrap_or(self.unknown);
        self.split(&plain(text)).iter().map(id).chain([self.end]).collect()
    }

    pub fn decode(&self, ids: &[u32]) -> String {
        let known = ids.iter().filter(|id| **id != self.end && **id != self.unknown);
        let text: String = known.filter_map(|id| self.names.get(*id as usize)).map(String::as_str).collect();
        text.replace(SPACE, " ").trim().to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_by_best_score_and_joins_back() {
        let scores = [("▁I", -1.0), ("▁", -3.0), ("'", -2.0), ("m", -4.0), ("'m", -2.5), ("▁here", -5.0), ("h", -9.0)]
            .map(|(p, s)| (p.to_string(), s));
        let ids = ["</s>", "<unk>", "▁I", "'m", "▁here", "▁"].iter().zip(0..).map(|(p, i)| (p.to_string(), i)).collect();
        let pieces = Pieces::new(scores.into(), ids).unwrap();
        assert_eq!(pieces.encode("I’m  here"), [2, 3, 4, 0]);
        assert_eq!(pieces.encode("I ♪"), [2, 5, 1, 0]);
        assert_eq!(pieces.decode(&[2, 3, 4, 0]), "I'm here");
    }

    #[test]
    fn reads_the_model_file() {
        // One piece "ab" with score -1.5 and a type, then a field to skip.
        let mut data = vec![0x0a, 11, 0x0a, 2, b'a', b'b', 0x15];
        data.extend((-1.5f32).to_le_bytes());
        data.extend([0x18, 1, 0x10, 5]);
        assert_eq!(read_model(&data).unwrap(), HashMap::from([("ab".to_string(), -1.5)]));
        assert_eq!(read_model(&data[..8]), None);
    }
}
