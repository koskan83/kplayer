//! What the home page has besides the servers: the ways to everything else, and the videos of this
//! computer that were begun.

use crate::web::Site;
use crate::{Card, LinkIcon, files, folders};
use kplayer_jellyfin::Item;
use std::collections::BTreeSet;
use std::path::Path;
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};
use windows_sys::Win32::System::SystemInformation::GetLocalTime;

/// Files of this computer that are offered to go on with.
pub const BEGUN: usize = 12;
/// A disk of the network that is off must not hold up the page.
const FOUND_WITHIN: Duration = Duration::from_millis(1500);
const DAYS: [&str; 7] = ["Κυριακή", "Δευτέρα", "Τρίτη", "Τετάρτη", "Πέμπτη", "Παρασκευή", "Σάββατο"];
const MONTHS: [&str; 12] = [
    "Ιανουαρίου", "Φεβρουαρίου", "Μαρτίου", "Απριλίου", "Μαΐου", "Ιουνίου", "Ιουλίου", "Αυγούστου", "Σεπτεμβρίου", "Οκτωβρίου",
    "Νοεμβρίου", "Δεκεμβρίου",
];

/// "Καλησπέρα · Κυριακή 27 Δεκεμβρίου"
pub fn greeting() -> String {
    let mut now = Default::default();
    // SAFETY: Windows fills it in.
    unsafe { GetLocalTime(&mut now) };
    greeting_at(now.wHour, now.wDayOfWeek, now.wDay, now.wMonth)
}

/// `weekday`: 0 for Sunday. `month`: 1 for January.
fn greeting_at(hour: u16, weekday: u16, day: u16, month: u16) -> String {
    let hello = if (5..12).contains(&hour) { "Καλημέρα" } else { "Καλησπέρα" };
    format!("{hello} · {} {day} {}", DAYS[weekday as usize % 7], MONTHS[(month.max(1) as usize - 1) % 12])
}

/// The ways to everything that is not in the lines below. The ids are those of `Library.shortcut`.
/// `signed_in`: some server is there, or will be.
pub fn shortcuts(signed_in: bool, sites: &[Site]) -> Vec<Card> {
    let card = |id: &str, title: &str, icon| Card { id: id.into(), title: title.into(), icon, ..Default::default() };
    let mut all = vec![
        card("open", "Αρχείο", LinkIcon::Open),
        card("files", "Φάκελοι", LinkIcon::Folder),
        card("tv", "Τηλεόραση", LinkIcon::Live),
    ];
    all.extend(sites.iter().map(|&site| card(site.id(), site.title(), crate::app::site_icon(site))));
    if !signed_in {
        all.push(card("jellyfin", "Jellyfin", LinkIcon::Server));
        all.push(card("plex", "Plex", LinkIcon::Plex));
    }
    all
}

/// Whether a file is somewhere below a folder.
fn is_below(file: &str, folder: &str) -> bool {
    let (file, folder) = (file.to_lowercase(), folder.to_lowercase());
    file.strip_prefix(folder.trim_end_matches('\\')).is_some_and(|rest| rest.starts_with('\\'))
}

/// Without what is in folders that the user has hidden.
pub fn without_hidden(mut items: Vec<Item>, hidden: &BTreeSet<String>) -> Vec<Item> {
    let folders: Vec<_> = hidden.iter().filter_map(|h| folders::path_of(h)).collect();
    items.retain(|i| files::path(i).is_none_or(|file| !folders.iter().any(|f| is_below(file, f))));
    items
}

/// Begins to look which files are still there. What it gives back waits for the answer.
pub fn still_there(items: Vec<Item>) -> impl FnOnce() -> Vec<Item> {
    let (tx, answers) = channel();
    let until = Instant::now() + FOUND_WITHIN;
    for (n, item) in items.iter().enumerate() {
        let (tx, path) = (tx.clone(), files::path(item).unwrap_or_default().to_string());
        std::thread::spawn(move || tx.send((n, Path::new(&path).exists())));
    }
    move || {
        // Ends early once all have answered.
        drop(tx);
        let mut there = vec![false; items.len()];
        while let Ok((n, found)) = answers.recv_timeout(until.saturating_duration_since(Instant::now())) {
            there[n] = found;
        }
        items.into_iter().zip(there).filter_map(|(item, there)| there.then_some(item)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn greets_by_the_clock() {
        assert_eq!(greeting_at(9, 0, 27, 12), "Καλημέρα · Κυριακή 27 Δεκεμβρίου");
        assert_eq!(greeting_at(12, 6, 1, 1), "Καλησπέρα · Σάββατο 1 Ιανουαρίου");
        assert_eq!(greeting_at(2, 1, 3, 5), "Καλησπέρα · Δευτέρα 3 Μαΐου");
        assert!(greeting().contains(" · "));
    }

    #[test]
    fn offers_only_the_sites_that_are_shown() {
        let ids = |sites: &[Site]| shortcuts(true, sites).iter().map(|c| c.id.to_string()).collect::<Vec<_>>();
        assert_eq!(ids(&[Site::Prime]), ["open", "files", "tv", "prime"]);
        assert_eq!(ids(&[]), ["open", "files", "tv"]);
    }

    #[test]
    fn hidden_folders_stay_hidden() {
        let items = || [r"D:\Κρυφά\α.mkv", r"D:\Κρυφά 2\β.mkv", r"\\nas\video\γ.mkv"].map(|p| files::item(Path::new(p))).to_vec();
        let left = |hidden: &[&str]| {
            let hidden = hidden.iter().map(|h| folders::item(h).id).collect();
            without_hidden(items(), &hidden).iter().map(|i| i.title().to_string()).collect::<String>()
        };
        assert_eq!(left(&[]), "αβγ");
        assert_eq!(left(&[r"d:\κρυφά"]), "βγ");
        assert_eq!(left(&[r"D:\"]), "γ");
        assert_eq!(left(&[r"\\NAS\video"]), "αβ");
    }

    #[test]
    fn leaves_out_files_that_are_gone() {
        let file = std::env::temp_dir().join(format!("kplayer-home-{}.mkv", std::process::id()));
        std::fs::write(&file, "").unwrap();
        let found = still_there(vec![files::item(Path::new(r"D:\λείπει\α.mkv")), files::item(&file)])();
        std::fs::remove_file(&file).unwrap();
        assert_eq!(found, [files::item(&file)]);
    }
}
