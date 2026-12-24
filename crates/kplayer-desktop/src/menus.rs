//! What the pop-up lists of the player contain, and what choosing a line does.

use crate::{MenuKind, MenuRow};
use kplayer_mpv::Mpv;
use std::path::Path;

pub const SPEEDS: [f64; 7] = [0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0];

const SUBTITLE_FILES: [&str; 8] = ["srt", "ass", "ssa", "vtt", "sub", "sup", "smi", "ttml"];

#[derive(Debug, Clone, PartialEq)]
pub struct Chapter {
    pub start: f64,
    pub title: String,
}

pub fn is_subtitle(path: &str) -> bool {
    let extension = Path::new(path).extension().and_then(|e| e.to_str()).unwrap_or("");
    SUBTITLE_FILES.iter().any(|s| s.eq_ignore_ascii_case(extension))
}

pub fn speed_text(speed: f64) -> String {
    format!("{}×", (speed * 100.0).round() / 100.0)
}

/// The next listed speed above or below the current one, which may lie between two.
pub fn next_speed(current: f64, faster: bool) -> f64 {
    let found = if faster {
        SPEEDS.iter().find(|s| **s > current + 0.001)
    } else {
        SPEEDS.iter().rev().find(|s| **s < current - 0.001)
    };
    found.copied().unwrap_or(current)
}

fn track_text(kind: &str, id: &str, title: &str, language: &str) -> String {
    let kind = if kind == "audio" { "Ήχος" } else { "Υπότιτλοι" };
    match (title, language) {
        ("", "") => format!("{kind} {id}"),
        ("", language) => format!("{kind} {id} [{language}]"),
        (title, "") => title.to_string(),
        (title, language) => format!("{title} [{language}]"),
    }
}

fn tracks(mpv: &Mpv, kind: &str) -> Vec<MenuRow> {
    let count = mpv.get_f64("track-list/count").unwrap_or(0.0) as usize;
    (0..count)
        .filter_map(|i| {
            let get = |what: &str| mpv.get_string(&format!("track-list/{i}/{what}")).unwrap_or_default();
            if get("type") != kind {
                return None;
            }
            let id = get("id");
            Some(MenuRow {
                text: track_text(kind, &id, &get("title"), &get("lang")).into(),
                checked: get("selected") == "yes",
                id: id.into(),
            })
        })
        .collect()
}

pub fn chapters(mpv: &Mpv) -> Vec<Chapter> {
    let count = mpv.get_f64("chapter-list/count").unwrap_or(0.0) as usize;
    (0..count)
        .map(|i| Chapter {
            start: mpv.get_f64(&format!("chapter-list/{i}/time")).unwrap_or(0.0),
            title: mpv
                .get_string(&format!("chapter-list/{i}/title"))
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| format!("Κεφάλαιο {}", i + 1)),
        })
        .collect()
}

pub fn rows(kind: MenuKind, mpv: &Mpv, chapters: &[Chapter]) -> Vec<MenuRow> {
    match kind {
        MenuKind::None => Vec::new(),
        MenuKind::Audio => tracks(mpv, "audio"),
        MenuKind::Subtitles => {
            let tracks = tracks(mpv, "sub");
            let off = MenuRow {
                text: "Χωρίς υπότιτλους".into(),
                id: "no".into(),
                checked: !tracks.iter().any(|t| t.checked),
            };
            std::iter::once(off).chain(tracks).collect()
        }
        MenuKind::Speed => {
            let now = mpv.get_f64("speed").unwrap_or(1.0);
            SPEEDS
                .iter()
                .map(|s| MenuRow {
                    text: speed_text(*s).into(),
                    id: s.to_string().into(),
                    checked: (s - now).abs() < 0.001,
                })
                .collect()
        }
        MenuKind::Chapters => {
            let now = mpv.get_f64("chapter").unwrap_or(-1.0);
            chapters
                .iter()
                .enumerate()
                .map(|(i, c)| MenuRow {
                    text: format!("{}  {}", crate::pages::clock(c.start), c.title).into(),
                    id: i.to_string().into(),
                    checked: i as f64 == now,
                })
                .collect()
        }
    }
}

/// The time and the chapter there, for the seek bar.
pub fn place_text(seconds: f64, chapters: &[Chapter]) -> String {
    let time = crate::pages::clock(seconds);
    match chapters.iter().rev().find(|c| c.start <= seconds) {
        Some(c) => format!("{time}  {}", c.title),
        None => time,
    }
}

/// The mpv property that a line of this list sets.
pub fn property(kind: MenuKind) -> Option<&'static str> {
    match kind {
        MenuKind::None => None,
        MenuKind::Audio => Some("aid"),
        MenuKind::Subtitles => Some("sid"),
        MenuKind::Speed => Some("speed"),
        MenuKind::Chapters => Some("chapter"),
    }
}

/// Going past the last chapter would end the film, so that is not offered.
pub fn has_next_chapter(mpv: &Mpv) -> bool {
    let count = mpv.get_f64("chapter-list/count").unwrap_or(0.0);
    mpv.get_f64("chapter").is_some_and(|now| now + 1.0 < count)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speeds_step_and_stop_at_the_ends() {
        assert_eq!(next_speed(1.0, true), 1.25);
        assert_eq!(next_speed(1.1, false), 1.0);
        assert_eq!(next_speed(2.0, true), 2.0);
        assert_eq!(next_speed(0.5, false), 0.5);
        assert_eq!(speed_text(1.0), "1×");
        assert_eq!(speed_text(1.25), "1.25×");
    }

    #[test]
    fn knows_subtitle_files() {
        assert!(is_subtitle(r"D:\Ταινία.el.SRT"));
        assert!(!is_subtitle(r"D:\Ταινία.mkv"));
        assert!(!is_subtitle("srt"));
    }

    #[test]
    fn names_the_place_on_the_bar() {
        let chapters = [(0.0, "Αρχή"), (60.0, "Μέση")].map(|(start, title)| Chapter { start, title: title.into() });
        assert_eq!(place_text(59.0, &chapters), "0:59  Αρχή");
        assert_eq!(place_text(61.0, &chapters), "1:01  Μέση");
        assert_eq!(place_text(5.0, &[]), "0:05");
    }

    #[test]
    fn names_tracks() {
        assert_eq!(track_text("audio", "2", "", ""), "Ήχος 2");
        assert_eq!(track_text("sub", "1", "", "el"), "Υπότιτλοι 1 [el]");
        assert_eq!(track_text("sub", "1", "SDH", "en"), "SDH [en]");
    }
}
