//! What the pop-up lists of the player contain, and what choosing a line does.

use crate::keys::{ENTRIES, Entry};
use crate::names::{self, Track};
use crate::{MenuKind, MenuRow};
use kplayer_mpv::Mpv;
use std::path::Path;

pub const SPEEDS: [f64; 7] = [0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0];

pub const SUBTITLE_FILES: [&str; 8] = ["srt", "ass", "ssa", "vtt", "sub", "sup", "smi", "ttml"];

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

fn tracks(mpv: &Mpv, audio: bool) -> Vec<Track> {
    let count = mpv.get_f64("track-list/count").unwrap_or(0.0) as usize;
    (0..count)
        .filter_map(|i| {
            let name = |what: &str| format!("track-list/{i}/{what}");
            let get = |what: &str| mpv.get_string(&name(what)).unwrap_or_default();
            (get("type") == if audio { "audio" } else { "sub" }).then(|| Track {
                audio,
                id: get("id"),
                title: get("title"),
                language: get("lang"),
                codec: get("codec"),
                channels: mpv.get_f64(&name("demux-channel-count")).unwrap_or(0.0) as u32,
                external: get("external") == "yes",
                forced: get("forced") == "yes",
                // The second one is only read, for the live translation.
                selected: get("selected") == "yes" && get("main-selection") != "1",
            })
        })
        .collect()
}

/// The track that is on.
pub fn selected(mpv: &Mpv, audio: bool) -> Option<Track> {
    tracks(mpv, audio).into_iter().find(|t| t.selected)
}

fn track_rows(tracks: &[Track]) -> Vec<MenuRow> {
    let names = names::all(tracks);
    let rows = tracks.iter().zip(names);
    rows.map(|(t, name)| MenuRow { text: name.into(), checked: t.selected, id: t.id.as_str().into(), ..Default::default() }).collect()
}

/// What the list of the right click depends on.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Now {
    pub paused: bool,
    pub live: bool,
    pub next: bool,
    pub chapters: bool,
    pub muted: bool,
    pub fullscreen: bool,
    pub looping: bool,
    pub on_top: bool,
    pub info: bool,
    pub aspect: &'static str,
    pub speed: String,
}

/// Everything else that the player can do, with its keys.
pub fn actions(now: &Now) -> Vec<MenuRow> {
    let wanted = |e: &&Entry| {
        !e.text.is_empty()
            && match e.id {
                "next" => now.next && !now.live,
                "chapters" => now.chapters && !now.live,
                "speed" | "find-subs" => !now.live,
                _ => !(now.live && e.action.needs_time()),
            }
    };
    let mut group = false;
    let mut rows: Vec<MenuRow> = Vec::new();
    for e in &ENTRIES {
        // The line stays when the first of the group is missing.
        group |= e.group;
        if !wanted(&e) {
            continue;
        }
        let text = match e.id {
            "pause" if now.paused => "Αναπαραγωγή".into(),
            "aspect" => format!("{}: {}", e.text, now.aspect),
            "speed" => format!("{}: {}", e.text, now.speed),
            _ => e.text.to_string(),
        };
        let checked = match e.id {
            "loop" => now.looping,
            "on-top" => now.on_top,
            "fullscreen" => now.fullscreen,
            "mute" => now.muted,
            "info" => now.info,
            _ => false,
        };
        let group = std::mem::take(&mut group) && !rows.is_empty();
        rows.push(MenuRow { text: text.into(), id: e.id.into(), checked, keys: e.keys.into(), group });
    }
    rows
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
        MenuKind::None | MenuKind::More | MenuKind::Context => Vec::new(),
        MenuKind::Audio => track_rows(&tracks(mpv, true)),
        MenuKind::Subtitles => {
            let tracks = track_rows(&tracks(mpv, false));
            let off = MenuRow {
                text: "Χωρίς υπότιτλους".into(),
                id: "no".into(),
                checked: !tracks.iter().any(|t| t.checked),
                ..Default::default()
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
                    ..Default::default()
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
                    ..Default::default()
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
        MenuKind::None | MenuKind::More | MenuKind::Context => None,
        MenuKind::Audio => Some("aid"),
        MenuKind::Subtitles => Some("sid"),
        MenuKind::Speed => Some("speed"),
        MenuKind::Chapters => Some("chapter"),
    }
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
    fn lists_what_can_be_done_now() {
        let ids = |now: &Now| actions(now).iter().map(|r| r.id.to_string()).collect::<Vec<_>>();
        let film = ids(&Now::default());
        assert!(film.contains(&"go-to".into()) && !film.contains(&"next".into()) && !film.contains(&"back".into()));
        let live = ids(&Now { live: true, next: true, chapters: true, ..Default::default() });
        assert!(["go-to", "next", "chapters", "speed"].iter().all(|id| !live.contains(&id.to_string())));
        // The line above the group moves to the first that is left.
        let rows = actions(&Now { paused: true, ..Default::default() });
        assert_eq!(rows[0].text, "Αναπαραγωγή");
        assert!(rows.iter().any(|r| r.id == "speed" && r.group));
    }
}
