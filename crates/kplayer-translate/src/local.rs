//! Translates from English to Greek on this computer.

use crate::subs::Cue;
use crate::{Engine, Problem};
use crate::marian::{Marian, PAD};
use crate::pieces::Pieces;
use crate::units;
use std::path::Path;
use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};

/// Candidates kept for each sentence. More is slower and hardly better.
const BEAMS: usize = 3;
/// Sentences translated together.
const TOGETHER: usize = 8;

pub struct Local {
    model: Marian,
    pieces: Pieces,
    pool: rayon::ThreadPool,
}

struct Beam {
    sentence: usize,
    score: f32,
    ids: Vec<u32>,
}

/// Longer candidates have lower totals, so they are compared per piece.
fn quality(score: f32, length: usize) -> f32 {
    score / length as f32
}

/// The most likely pieces of a row. The fill piece is never one of them.
fn likeliest(row: &[f32]) -> [(u32, f32); BEAMS] {
    let mut best = [(0, f32::NEG_INFINITY); BEAMS];
    for (id, score) in row.iter().enumerate().take(PAD as usize) {
        if *score > best[BEAMS - 1].1 {
            let place = best.iter().position(|b| *score > b.1).unwrap_or(BEAMS - 1);
            best[place..].rotate_right(1);
            best[place] = (id as u32, *score);
        }
    }
    best
}

impl Local {
    pub fn load(dir: &Path) -> Result<Self, Problem> {
        // Half the processor at most, and only when nothing else wants it: the video comes first.
        let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads((cores / 2).clamp(1, 8))
            .start_handler(|_| {
                // SAFETY: the handle stands for the calling thread and needs no closing.
                unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) };
            })
            .build()
            .map_err(|e| Problem::Stop(e.to_string()))?;
        let model = pool.install(|| Marian::load(&dir.join("model.safetensors")));
        let model = model.map_err(|e| Problem::Stop(format!("Δεν άνοιξε το μοντέλο: {e}")))?;
        Ok(Self { model, pieces: Pieces::load(dir)?, pool })
    }

    pub fn sentences(&self, sentences: &[String]) -> Result<Vec<String>, Problem> {
        // Sentences of similar length together, so that little work goes into filling up.
        let mut order: Vec<(usize, Vec<u32>)> = sentences.iter().map(|s| self.pieces.encode(s)).enumerate().collect();
        order.sort_by_key(|(_, ids)| ids.len());
        let mut out = vec![String::new(); sentences.len()];
        for group in order.chunks(TOGETHER) {
            let ids: Vec<Vec<u32>> = group.iter().map(|(_, ids)| ids.clone()).collect();
            let found = self.pool.install(|| self.search(&ids)).map_err(|e| Problem::Stop(e.to_string()))?;
            for ((i, _), ids) in group.iter().zip(found) {
                out[*i] = self.pieces.decode(&ids);
            }
        }
        Ok(out)
    }

    fn search(&self, sentences: &[Vec<u32>]) -> candle_core::Result<Vec<Vec<u32>>> {
        let mut state = self.model.read(sentences)?;
        let limit = |s: usize| sentences[s].len() * 2 + 10;
        let mut done: Vec<Option<(f32, Vec<u32>)>> = vec![None; sentences.len()];
        let mut beams: Vec<Beam> =
            (0..sentences.len()).map(|sentence| Beam { sentence, score: 0.0, ids: Vec::new() }).collect();
        while !beams.is_empty() {
            let last: Vec<u32> = beams.iter().map(|b| b.ids.last().copied().unwrap_or(PAD)).collect();
            let scores = self.model.step(&last, &mut state)?;
            let (mut kept, mut rows) = (Vec::new(), Vec::new());
            let mut from = 0;
            while from < beams.len() {
                let sentence = beams[from].sentence;
                let to = from + beams[from..].iter().take_while(|b| b.sentence == sentence).count();
                let mut next: Vec<(f32, usize, u32)> = (from..to)
                    .flat_map(|row| likeliest(&scores[row]).map(|(id, score)| (beams[row].score + score, row, id)))
                    .collect();
                next.sort_by(|a, b| b.0.total_cmp(&a.0));
                let length = beams[from].ids.len() + 1;
                let mut open: Vec<(Beam, usize)> = Vec::new();
                for (score, row, id) in next.into_iter().take(BEAMS) {
                    let ids: Vec<u32> = beams[row].ids.iter().copied().chain([id]).collect();
                    if id == self.pieces.end || length >= limit(sentence) {
                        let quality = quality(score, length);
                        if done[sentence].as_ref().is_none_or(|(best, _)| quality > *best) {
                            done[sentence] = Some((quality, ids));
                        }
                    } else {
                        open.push((Beam { sentence, score, ids }, row));
                    }
                }
                // Finished once no open candidate is better than the best complete one.
                let best = open.first().map(|(b, _)| quality(b.score, length));
                let finished = matches!((&done[sentence], best), (Some((done, _)), Some(open)) if *done >= open);
                if !finished {
                    for (beam, row) in open {
                        kept.push(beam);
                        rows.push(row as u32);
                    }
                }
                from = to;
            }
            if !rows.is_empty() && !rows.iter().copied().eq(0..beams.len() as u32) {
                state.select(&rows)?;
            }
            beams = kept;
        }
        Ok(done.into_iter().map(|d| d.map(|(_, ids)| ids).unwrap_or_default()).collect())
    }
}

impl Engine for Local {
    fn together(&self, _: bool) -> usize {
        TOGETHER
    }

    fn translate(&mut self, cues: &[Cue], wanted: &[usize]) -> Result<Vec<(usize, String)>, Problem> {
        let units = units::plan(cues, wanted);
        let sentences: Vec<String> = units.iter().flat_map(|u| u.sentences.clone()).collect();
        let answers = self.sentences(&sentences)?;
        let mut rest = answers.as_slice();
        let mut found = Vec::new();
        for unit in &units {
            let (own, after) = rest.split_at(unit.sentences.len());
            found.extend(unit.finish(own));
            rest = after;
        }
        found.retain(|(_, text)| !text.trim().is_empty());
        Ok(found)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_likeliest() {
        let found = likeliest(&[-5.0, -1.0, -3.0, -2.0, -4.0]);
        assert_eq!(found.map(|(id, _)| id), [1, 3, 2]);
    }
}
