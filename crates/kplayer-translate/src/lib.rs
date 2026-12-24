//! Translates subtitles to Greek, with Gemini or with a model on this computer.

pub mod gemini;
mod job;
mod local;
mod marian;
pub mod mkv;
pub mod model;
mod pieces;
pub mod subs;
mod units;

pub use gemini::Gemini;
pub use job::{Job, Update, cache_name, save};
pub use local::Local;
pub use subs::Cue;
use std::time::Duration;

/// Why some lines were not translated.
#[derive(Debug, Clone, PartialEq)]
pub enum Problem {
    /// Nothing more can be translated now; the text is for the user.
    Stop(String),
    /// Try again after this long.
    Wait(Duration),
    Offline,
}

pub trait Engine {
    /// How many cues to give it at a time.
    fn together(&self, first: bool) -> usize;
    /// Translates some of the cues. Those missing from the answer are asked for again.
    fn translate(&mut self, cues: &[Cue], wanted: &[usize]) -> Result<Vec<(usize, String)>, Problem>;
}
