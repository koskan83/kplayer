//! The words that appear for a moment over the video, and the small sums behind them.

use crate::pages::clock;
use std::time::{Duration, Instant};

/// How long they stay.
pub const SHOWN: Duration = Duration::from_millis(1200);
/// A second click within this makes it a double one.
const CLICK: Duration = Duration::from_millis(250);
/// The longest that Windows can take for a double click.
const SLOW_CLICK: Duration = Duration::from_millis(900);
/// What a mouse wheel gives for one notch.
const NOTCH: f32 = 60.0;

/// "10 δευτ.", "2 λεπτά", "1:10".
fn span(seconds: f64) -> String {
    match seconds.abs().round() as u64 {
        60 => "1 λεπτό".into(),
        s if s < 60 => format!("{s} δευτ."),
        s if s % 60 == 0 => format!("{} λεπτά", s / 60),
        s => clock(s as f64),
    }
}

/// Steps through the video that follow each other quickly are shown as one.
#[derive(Default)]
pub struct Steps {
    from: f64,
    total: f64,
    last: Option<Instant>,
}

impl Steps {
    /// The words for one more step. A duration of 0 is not known.
    pub fn add(&mut self, step: f64, position: f64, duration: f64, now: Instant) -> String {
        let going = self.last.is_some_and(|t| now - t < SHOWN) && self.total * step > 0.0;
        if !going {
            (self.from, self.total) = (position, 0.0);
        }
        self.last = Some(now);
        self.total += step;
        let end = if duration > 0.0 { duration } else { f64::MAX };
        let sign = if self.total < 0.0 { '−' } else { '+' };
        format!("{sign}{} · {}", span(self.total), clock((self.from + self.total).clamp(0.0, end)))
    }
}

/// Tells one click from two, without pausing in between.
#[derive(Default)]
pub struct Clicks {
    waiting: Option<Instant>,
    counted: Option<Instant>,
}

impl Clicks {
    pub fn click(&mut self, now: Instant) {
        self.waiting = Some(now);
    }

    /// True once, when no second click has come.
    pub fn is_single(&mut self, now: Instant) -> bool {
        let single = self.waiting.is_some_and(|t| now - t >= CLICK);
        if single {
            (self.waiting, self.counted) = (None, Some(now));
        }
        single
    }

    /// True when the first of the two was slow and has already counted as single.
    pub fn double(&mut self, now: Instant) -> bool {
        self.waiting = None;
        self.counted.take().is_some_and(|t| now - t < SLOW_CLICK)
    }
}

/// Turns the small movements of a touchpad into whole steps.
#[derive(Default)]
pub struct Wheel {
    left: f32,
    volume: bool,
}

impl Wheel {
    pub fn turn(&mut self, delta: f32, volume: bool) -> i32 {
        if volume != self.volume || delta * self.left < 0.0 {
            self.left = 0.0;
        }
        self.volume = volume;
        self.left += delta;
        let steps = (self.left / NOTCH).trunc();
        self.left -= steps * NOTCH;
        steps as i32
    }
}

/// "1:02:30", "12:30" or "12.30" in seconds. A single number is minutes.
pub fn read_time(text: &str) -> Option<f64> {
    let parts = text.trim().split([':', '.', ',']).map(|p| p.trim().parse::<u32>().ok()).collect::<Option<Vec<_>>>()?;
    let seconds = match parts[..] {
        [m] => m as f64 * 60.0,
        [m, s] if s < 60 => m as f64 * 60.0 + s as f64,
        [h, m, s] if m < 60 && s < 60 => h as f64 * 3600.0 + (m * 60 + s) as f64,
        _ => return None,
    };
    Some(seconds)
}

/// "0.0s", "+0.3s".
pub fn delay_text(seconds: f64) -> String {
    let tenths = (seconds * 10.0).round() / 10.0;
    if tenths == 0.0 { "0.0s".into() } else { format!("{tenths:+.1}s").replace('-', "−") }
}

/// Where the subtitles stand; 100 is the bottom.
pub fn place_text(position: u32) -> String {
    if position >= 100 { "κάτω".into() } else { format!("+{}%", 100 - position) }
}

/// The time gone and the time left, each with the whole.
pub fn times(position: f64, duration: f64) -> (String, String) {
    let whole = clock(duration);
    (format!("{} / {whole}", clock(position)), format!("−{} / {whole}", clock((duration - position).max(0.0))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quick_steps_add_up() {
        let (mut steps, start) = (Steps::default(), Instant::now());
        let at = |ms| start + Duration::from_millis(ms);
        assert_eq!(steps.add(10.0, 744.0, 3600.0, at(0)), "+10 δευτ. · 12:34");
        // The position of mpv may already have moved.
        assert_eq!(steps.add(10.0, 754.0, 3600.0, at(300)), "+20 δευτ. · 12:44");
        assert_eq!(steps.add(-10.0, 764.0, 3600.0, at(600)), "−10 δευτ. · 12:34");
        assert_eq!(steps.add(-60.0, 30.0, 3600.0, at(3000)), "−1 λεπτό · 0:00");
        assert_eq!(steps.add(600.0, 3500.0, 3600.0, at(3100)), "+10 λεπτά · 1:00:00");
    }

    #[test]
    fn a_double_click_is_not_a_single_one() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut clicks = Clicks::default();
        clicks.click(at(0));
        assert!(!clicks.is_single(at(100)));
        clicks.click(at(150));
        assert!(!clicks.double(at(150)) && !clicks.is_single(at(900)));
        // A slow one has paused; that is taken back.
        clicks.click(at(1000));
        assert!(clicks.is_single(at(1250)) && !clicks.is_single(at(1300)));
        clicks.click(at(1400));
        assert!(clicks.double(at(1400)) && !clicks.is_single(at(2000)));
        // One long ago does not count.
        clicks.click(at(3000));
        assert!(clicks.is_single(at(3300)));
        clicks.click(at(9000));
        clicks.click(at(9100));
        assert!(!clicks.double(at(9100)));
    }

    #[test]
    fn wheels_and_touchpads_give_steps() {
        let mut wheel = Wheel::default();
        assert_eq!(wheel.turn(60.0, false), 1);
        assert_eq!(wheel.turn(-120.0, false), -2);
        assert_eq!((wheel.turn(25.0, false), wheel.turn(25.0, false), wheel.turn(25.0, false)), (0, 0, 1));
        // What was left belongs to something else.
        assert_eq!(wheel.turn(50.0, true), 0);
    }

    #[test]
    fn reads_typed_times() {
        assert_eq!(read_time(" 12:30 "), Some(750.0));
        assert_eq!(read_time("12.30"), Some(750.0));
        assert_eq!(read_time("1:02:30"), Some(3750.0));
        assert_eq!(read_time("90"), Some(5400.0));
        for bad in ["", "a", "1:60", "1:75:00", "1:2:3:4", "-5", "1::2"] {
            assert_eq!(read_time(bad), None, "{bad}");
        }
    }

    #[test]
    fn small_texts() {
        assert_eq!((delay_text(0.04), delay_text(0.3), delay_text(-1.2)), ("0.0s".into(), "+0.3s".into(), "−1.2s".into()));
        assert_eq!((place_text(100), place_text(90)), ("κάτω".into(), "+10%".into()));
        assert_eq!(times(18.0, 120.0), ("0:18 / 2:00".into(), "−1:42 / 2:00".into()));
    }
}
