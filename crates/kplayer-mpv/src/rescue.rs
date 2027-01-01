//! For mpv a lost connection looks like the end of the file. This tells them apart, and goes on from the same place.

use crate::Mpv;
use std::time::{Duration, Instant};

/// Nearer to the end than this, in seconds, nothing is missing.
const NEAR: f64 = 10.0;
/// From here on a video counts as seen; its length may be written wrong by a little.
const ALMOST: f64 = 0.95;
/// Playing on for this long means that the connection is back.
const MOVED: f64 = 2.0;
/// What is waited after each attempt, in seconds.
const WAITS: [u64; 8] = [1, 2, 4, 8, 15, 15, 15, 15];
const TRIES_AT_THE_END: usize = 2;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum State {
    Plays,
    /// Stopped too early. It is being tried again.
    Lost,
    /// Tried for long enough. It waits, paused, and tries again when the user plays it.
    GaveUp,
    /// The real end.
    Ended,
}

/// For one video; the next one needs a new one.
#[derive(Debug, Default)]
pub struct Rescue {
    /// The last place that was seen, in seconds.
    last: f64,
    /// Attempts so far, and when the next may be. None while all is well.
    lost: Option<(usize, Instant)>,
    gave_up: bool,
}

impl Rescue {
    /// Where the video is, also while mpv itself does not know.
    pub fn position(&self) -> f64 {
        self.last
    }

    /// How often it has been tried since the connection was lost.
    pub fn tries(&self) -> usize {
        self.lost.map_or(0, |(tries, _)| tries)
    }

    /// Notes a place on the way. mpv may jump to the very end to have some picture; that is not one.
    fn at(&mut self, place: f64, duration: f64, seeking: bool) {
        if self.lost.is_none() {
            self.last = place;
        } else if (place - self.last).abs() > MOVED && !near_end(place, duration) {
            self.last = place;
            // The user may have chosen another place, which is not there yet either.
            self.lost = seeking.then(|| (0, Instant::now()));
            self.gave_up = false;
        }
    }

    /// At an end: what it is, and whether to try again now.
    fn end(&mut self, duration: f64, now: Instant) -> (State, bool) {
        if near_end(self.last, duration) {
            return (State::Ended, false);
        }
        let almost = self.last >= duration * ALMOST;
        let most = if almost { TRIES_AT_THE_END } else { WAITS.len() };
        let (tries, next) = self.lost.unwrap_or((0, now));
        if now < next {
            return (State::Lost, false);
        }
        if tries >= most {
            return (if almost { State::Ended } else { State::GaveUp }, false);
        }
        self.lost = Some((tries + 1, now + Duration::from_secs(WAITS[tries])));
        (State::Lost, true)
    }

    /// To be called often while a video from elsewhere is open.
    pub fn watch(&mut self, mpv: &Mpv) -> State {
        let duration = mpv.get_f64("duration").unwrap_or(0.0);
        if mpv.get_bool("eof-reached") != Some(true) {
            let seeking = mpv.get_bool("seeking") == Some(true);
            if let Some(place) = mpv.get_f64("time-pos") {
                self.at(place, duration, seeking);
            }
            // Until it has moved on, an attempt may still come to the same end.
            return if self.lost.is_some() { State::Lost } else { State::Plays };
        }
        if self.gave_up {
            if mpv.get_bool("pause") != Some(false) {
                return State::GaveUp;
            }
            (self.gave_up, self.lost) = (false, None);
        }
        let (state, again) = self.end(duration, Instant::now());
        if again {
            // Without this mpv would look for the place in what it has, and find the same end.
            let _ = mpv.command(&["drop-buffers"]);
            let _ = mpv.command(&["seek", &self.last.to_string(), "absolute+exact"]);
        }
        if state == State::GaveUp {
            self.gave_up = true;
            let _ = mpv.set("pause", "yes");
        }
        state
    }
}

fn near_end(place: f64, duration: f64) -> bool {
    // Without a length nothing can be told.
    duration <= 0.0 || duration - place <= NEAR.min(duration * (1.0 - ALMOST))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(place: f64) -> Rescue {
        Rescue { last: place, ..Default::default() }
    }

    /// Goes on trying until there is an answer, and counts.
    fn outcome(mut rescue: Rescue) -> (State, usize) {
        let mut now = Instant::now();
        let mut tries = 0;
        loop {
            match rescue.end(1000.0, now) {
                (State::Lost, again) => tries += usize::from(again),
                (state, _) => return (state, tries),
            }
            now += Duration::from_millis(500);
        }
    }

    #[test]
    fn tells_an_end_from_a_lost_connection() {
        assert_eq!(outcome(at(995.0)), (State::Ended, 0));
        assert_eq!(outcome(at(960.0)), (State::Ended, 2));
        assert_eq!(outcome(at(300.0)), (State::GaveUp, 8));
        assert_eq!(at(300.0).end(0.0, Instant::now()), (State::Ended, false));
    }

    #[test]
    fn keeps_the_place_while_lost() {
        let mut rescue = at(300.0);
        rescue.end(1000.0, Instant::now());
        // The picture from the very end.
        rescue.at(999.9, 1000.0, false);
        assert_eq!((rescue.position(), rescue.tries()), (300.0, 1));
        rescue.at(301.0, 1000.0, false);
        assert_eq!((rescue.position(), rescue.tries()), (300.0, 1));
        rescue.at(302.5, 1000.0, false);
        assert_eq!((rescue.position(), rescue.lost), (302.5, None));
    }

    #[test]
    fn follows_the_user_while_lost() {
        let mut rescue = at(300.0);
        rescue.end(1000.0, Instant::now());
        rescue.at(600.0, 1000.0, true);
        assert_eq!((rescue.position(), rescue.tries(), rescue.lost.is_some()), (600.0, 0, true));
    }
}
