//! Videos on this computer: where each one was left, and which file comes after it.

use crate::store;
use kplayer_jellyfin::Item;
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use windows_sys::Win32::UI::Shell::StrCmpLogicalW;

/// Files remembered.
const MOST: usize = 300;
/// Shorter than this does not count as having begun.
const BEGUN: f64 = 15.0;
const ID: &str = "file:";
const VIDEOS: [&str; 17] = [
    "mkv", "mp4", "m4v", "avi", "mov", "webm", "ts", "m2ts", "mts", "wmv", "flv", "mpg", "mpeg", "ogv", "ogm", "3gp", "vob",
];

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Left {
    path: String,
    /// Seconds.
    position: f64,
}

/// Unfinished files, last watched first.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Files {
    left: Vec<Left>,
}

fn same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

impl Files {
    pub fn load() -> Self {
        let text = store::files_file().and_then(|f| std::fs::read(f).ok()).unwrap_or_default();
        serde_json::from_slice(&text).unwrap_or_default()
    }

    pub fn save(&self) {
        let text = serde_json::to_vec_pretty(self).unwrap_or_default();
        if let Some(Err(e)) = store::files_file().map(|f| kplayer_translate::save(&f, &text)) {
            eprintln!("files.json not saved: {e}");
        }
    }

    pub fn note(&mut self, path: &str, position: f64, duration: f64) {
        self.left.retain(|l| !same(&l.path, path));
        // Credits at the end do not need watching.
        let ended = duration > 0.0 && position >= duration * 0.95;
        if !ended && position >= BEGUN {
            self.left.insert(0, Left { path: path.into(), position });
            self.left.truncate(MOST);
        }
    }

    /// Where to begin; 0 for a file that is new or was seen to the end.
    pub fn position(&self, path: &str) -> f64 {
        self.left.iter().find(|l| same(&l.path, path)).map_or(0.0, |l| l.position)
    }
}

/// The full path, so that a file is known however it was opened. Addresses stay as they are.
pub fn full(path: &str) -> String {
    let absolute = std::path::absolute(path).ok().filter(|p| p.is_file());
    absolute.map_or_else(|| path.into(), |p| p.to_string_lossy().into_owned())
}

/// The same shape as things from Jellyfin, so that it can be the next one to play.
fn item(path: &Path) -> Item {
    Item {
        id: format!("{ID}{}", path.to_string_lossy()),
        name: path.file_stem().map(|n| n.to_string_lossy().into_owned()),
        kind: "File".into(),
        ..Default::default()
    }
}

/// The file an item was made from.
pub fn path(item: &Item) -> Option<&str> {
    item.id.strip_prefix(ID)
}

fn is_video(path: &Path) -> bool {
    let extension = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    VIDEOS.iter().any(|v| v.eq_ignore_ascii_case(extension))
}

/// The order of Windows Explorer, where 2 comes before 10.
fn order(a: &str, b: &str) -> Ordering {
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<_>>();
    let (a, b) = (wide(a), wide(b));
    // SAFETY: both strings end in a zero and live through the call.
    unsafe { StrCmpLogicalW(a.as_ptr(), b.as_ptr()) }.cmp(&0)
}

fn name(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// The video after this one in its folder.
pub fn next(current: &str) -> Option<Item> {
    let current = Path::new(current);
    let files = std::fs::read_dir(current.parent()?).ok()?.filter_map(|e| Some(e.ok()?.path()));
    let mut videos: Vec<PathBuf> = files.filter(|p| is_video(p) && p.is_file()).collect();
    videos.sort_by(|a, b| order(&name(a), &name(b)));
    let at = videos.iter().position(|v| same(&name(v), &name(current)))?;
    videos.get(at + 1).map(|p| item(p))
}

/// Whether the names first differ in a number, like episodes do. Only then one follows the other by itself.
pub fn is_sequel(current: &str, next: &str) -> bool {
    let (a, b) = (name(Path::new(current)), name(Path::new(next)));
    let differ = a.chars().zip(b.chars()).find(|(a, b)| a != b);
    differ.is_some_and(|(a, b)| a.is_ascii_digit() && b.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remembers_where_files_stopped() {
        let mut files = Files::default();
        files.note(r"D:\Α.mkv", 300.0, 1000.0);
        assert_eq!(files.position(r"d:\α.MKV"), 300.0);
        files.note(r"D:\Α.mkv", 5.0, 1000.0);
        assert_eq!(files.position(r"D:\Α.mkv"), 0.0);
        files.note(r"D:\Α.mkv", 300.0, 1000.0);
        files.note(r"D:\Α.mkv", 990.0, 1000.0);
        assert_eq!(files, Files::default());
    }

    #[test]
    fn finds_the_next_file() {
        let dir = std::env::temp_dir().join(format!("kplayer-files-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["Σειρά 2.mkv", "Σειρά 10.mkv", "Σειρά 2.srt", "Σειρά 3.txt"] {
            std::fs::write(dir.join(name), "").unwrap();
        }
        let after = |name: &str| next(&dir.join(name).to_string_lossy()).map(|i| i.title().to_string());
        let found = (after("Σειρά 2.mkv"), after("Σειρά 10.mkv"), after("λείπει.mkv"));
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(found, (Some("Σειρά 10".into()), None, None));
    }

    #[test]
    fn only_episodes_follow_by_themselves() {
        assert!(is_sequel(r"D:\a\Show S01E09 One.mkv", r"D:\a\Show S01E10 Two.mkv"));
        assert!(!is_sequel(r"D:\a\Avatar.mkv", r"D:\a\Batman.mkv"));
    }
}
