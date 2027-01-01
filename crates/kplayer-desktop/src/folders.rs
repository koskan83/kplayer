//! Folders of this computer and of the network, shown like libraries.

use crate::{discs, files};
use crate::pages::{Layout, Page, Section};
use kplayer_jellyfin::Item;
use std::collections::BTreeSet;
use std::io::{Error, Result};
use std::os::windows::fs::MetadataExt;
use std::sync::Mutex;
use std::time::UNIX_EPOCH;
use windows_sys::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_BAD_NET_NAME, ERROR_BAD_NETPATH, ERROR_FILE_NOT_FOUND, ERROR_INVALID_PASSWORD, ERROR_LOGON_FAILURE,
    ERROR_NOT_READY, ERROR_PATH_NOT_FOUND,
};
use windows_sys::Win32::NetworkManagement::NetManagement::NetApiBufferFree;
use windows_sys::Win32::NetworkManagement::WNet::{
    CONNECT_INTERACTIVE, NETRESOURCEW, RESOURCETYPE_ANY, WNetAddConnection3W, WNetGetConnectionW,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_SYSTEM, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
    NetShareEnum, SHARE_INFO_1,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

const ID: &str = "folder:";
/// Kinds of drives, as `GetDriveTypeW` has them.
const NO_DRIVE: u32 = 1;
const NETWORK_DRIVE: u32 = 4;

/// The same shape as libraries of a server.
pub fn item(path: &str) -> Item {
    Item { id: format!("{ID}{path}"), name: Some(name(path)), kind: "LocalFolder".into(), ..Default::default() }
}

/// The folder an item was made from.
pub fn path(item: &Item) -> Option<&str> {
    path_of(&item.id)
}

pub fn path_of(id: &str) -> Option<&str> {
    id.strip_prefix(ID)
}

/// The last part: also of `\\server\share`, which has no file name for Windows.
fn name(path: &str) -> String {
    path.rsplit('\\').find(|p| !p.is_empty()).unwrap_or(path).to_string()
}

pub fn same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// What was typed as Windows wants it. Only whole paths: `D:\…`, `\\server\share`, also `smb://server/share`.
pub fn clean(text: &str) -> Option<String> {
    let text = text.trim().trim_matches('"').trim();
    let start = ["smb:", "file:"].into_iter().find(|s| text.get(..s.len()).is_some_and(|t| t.eq_ignore_ascii_case(s)));
    let path = text[start.map_or(0, str::len)..].replace('/', "\\");
    let is_drive = |p: &str| {
        let b = p.as_bytes();
        b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b.len() == 2 || b[2] == b'\\')
    };
    let bare = path.trim_matches('\\');
    if is_drive(bare) {
        return Some(if bare.len() == 2 { format!("{bare}\\") } else { bare.into() });
    }
    (path.starts_with("\\\\") && !bare.is_empty() && !bare.starts_with(['?', '.'])).then(|| format!("\\\\{bare}"))
}

/// The name of the computer when that is all there is, as in `\\server`.
fn only_server(path: &str) -> bool {
    path.strip_prefix("\\\\").is_some_and(|p| !p.contains('\\'))
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn text(wide: &[u16]) -> String {
    String::from_utf16_lossy(&wide[..wide.iter().position(|c| *c == 0).unwrap_or(wide.len())])
}

fn size(bytes: u64) -> String {
    match bytes as f64 / f64::from(1 << 20) {
        m if m >= 1024.0 => format!("{:.1} GB", m / 1024.0).replace('.', ","),
        m => format!("{:.0} MB", m.ceil()),
    }
}

/// Folders and videos, without what Windows Explorer hides.
fn read(path: &str) -> Result<(Vec<Item>, Vec<Item>)> {
    let (mut folders, mut videos) = (Vec::new(), Vec::new());
    for entry in std::fs::read_dir(path)? {
        let entry = entry?;
        // Windows has these at hand, so nothing more is asked of the network.
        let Ok(about) = entry.metadata() else { continue };
        let attributes = about.file_attributes();
        if attributes & (FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM) != 0 {
            continue;
        }
        let path = entry.path();
        // The folder of a disc is one video, not many pieces.
        let is_folder = attributes & FILE_ATTRIBUTE_DIRECTORY != 0 && !discs::is_folder(&path);
        let mut found = if is_folder {
            item(&path.to_string_lossy())
        } else if attributes & FILE_ATTRIBUTE_DIRECTORY != 0 {
            files::item(&path)
        } else if files::is_video(&path) {
            Item { overview: Some(size(about.len())), ..files::item(&path) }
        } else {
            continue;
        };
        let changed = about.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok());
        found.date_created = changed.map(|t| format!("{:020}", t.as_secs()));
        if is_folder { &mut folders } else { &mut videos }.push(found);
    }
    for list in [&mut folders, &mut videos] {
        list.sort_by(|a, b| files::order(a.title(), b.title()));
    }
    Ok((folders, videos))
}

/// The folders that a computer shares.
fn shares(server: &str) -> Result<Vec<Item>> {
    let (mut found, mut count, mut all) = (std::ptr::null_mut(), 0, 0);
    // SAFETY: the name ends in a zero; Windows makes the list, which is given back below.
    let result = unsafe {
        NetShareEnum(wide(server).as_ptr(), 1, &mut found, u32::MAX, &mut count, &mut all, std::ptr::null_mut())
    };
    let mut names = Vec::new();
    if !found.is_null() {
        // SAFETY: there are `count` of them, and each name ends in a zero.
        unsafe {
            for share in std::slice::from_raw_parts(found.cast::<SHARE_INFO_1>(), count as usize) {
                // The kind is 0 for folders; others are printers and what administrators use.
                if share.shi1_type == 0 {
                    let length = (0..).take_while(|n| *share.shi1_netname.add(*n) != 0).count();
                    names.push(String::from_utf16_lossy(std::slice::from_raw_parts(share.shi1_netname, length)));
                }
            }
            NetApiBufferFree(found.cast());
        }
    }
    if result != 0 {
        return Err(Error::from_raw_os_error(result as i32));
    }
    names.sort_by(|a, b| files::order(a, b));
    Ok(names.iter().map(|n| item(&format!("{server}\\{n}"))).collect())
}

fn list(path: &str) -> Result<(Vec<Item>, Vec<Item>)> {
    if only_server(path) { shares(path).map(|s| (s, Vec::new())) } else { read(path) }
}

fn code(e: &Error) -> u32 {
    e.raw_os_error().unwrap_or(0) as u32
}

/// Has Windows ask for a name and a password, if it does not know them. kplayer never sees them.
fn sign_in(path: &str) -> bool {
    static ASKING: Mutex<()> = Mutex::new(());
    // One question at a time.
    let Ok(_asking) = ASKING.try_lock() else { return false };
    let mut parts = path.trim_start_matches('\\').split('\\');
    let server = parts.next().unwrap_or_default();
    let mut remote = wide(&format!("\\\\{server}\\{}", parts.next().unwrap_or("IPC$")));
    let resource = NETRESOURCEW { dwType: RESOURCETYPE_ANY, lpRemoteName: remote.as_mut_ptr(), ..Default::default() };
    // SAFETY: the strings live through the call; the window is ours, or there is none.
    unsafe {
        let (mut window, mut process) = (GetForegroundWindow(), 0);
        GetWindowThreadProcessId(window, &mut process);
        if process != std::process::id() {
            window = std::ptr::null_mut();
        }
        WNetAddConnection3W(window, &resource, std::ptr::null(), std::ptr::null(), CONNECT_INTERACTIVE) == 0
    }
}

fn problem(e: &Error) -> String {
    match code(e) {
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => "δεν υπάρχει ή δεν είναι συνδεδεμένος".into(),
        ERROR_BAD_NETPATH | ERROR_BAD_NET_NAME => "δεν βρέθηκε στο δίκτυο".into(),
        ERROR_ACCESS_DENIED | ERROR_LOGON_FAILURE | ERROR_INVALID_PASSWORD => "δεν έχεις πρόσβαση".into(),
        ERROR_NOT_READY => "ο δίσκος δεν είναι έτοιμος".into(),
        _ => e.to_string(),
    }
}

fn section(title: &str, items: Vec<Item>) -> Section {
    Section { title: title.into(), layout: Layout::Files, items }
}

fn is_hidden(item: &Item, hidden: &BTreeSet<String>) -> bool {
    hidden.iter().any(|h| same(h, &item.id))
}

fn page(sections: Vec<Section>, problem: Option<String>) -> Page {
    let sections = sections.into_iter().filter(|s| !s.items.is_empty()).collect();
    Page { sections, problem, ..Default::default() }
}

/// What is in a folder.
pub fn open(path: &str, hidden: &BTreeSet<String>) -> Page {
    let refused = |e: &Error| matches!(code(e), ERROR_ACCESS_DENIED | ERROR_LOGON_FAILURE | ERROR_INVALID_PASSWORD);
    let mut found = list(path);
    if path.starts_with("\\\\") && found.as_ref().is_err_and(refused) && sign_in(path) {
        found = list(path);
    }
    match found {
        Ok((mut folders, videos)) => {
            folders.retain(|f| !is_hidden(f, hidden));
            page(vec![section("Φάκελοι", folders), section("Βίντεο", videos)], None)
        }
        Err(e) => page(Vec::new(), Some(format!("Δεν άνοιξε ο φάκελος: {}.", problem(&e)))),
    }
}

/// Whether a video comes over a network, where the connection may be lost.
pub fn is_distant(path: &str) -> bool {
    if path.contains("://") || (path.starts_with("\\\\") && !path.starts_with(r"\\?\") && !path.starts_with(r"\\.\")) {
        return true;
    }
    // SAFETY: the string ends in a zero.
    path.get(..2).is_some_and(|d| d.ends_with(':') && unsafe { GetDriveTypeW(wide(&format!("{d}\\")).as_ptr()) } == NETWORK_DRIVE)
}

/// The drives of this computer, also those that are folders of the network.
fn drives() -> Vec<Item> {
    // SAFETY: takes nothing.
    let there = unsafe { GetLogicalDrives() };
    let letters = (0..26u8).filter(|n| there & (1 << n) != 0).map(|n| char::from(b'A' + n));
    let drive = |letter: char| {
        let root = format!("{letter}:\\");
        let mut about = [0u16; 512];
        // SAFETY: the strings end in a zero and the size is that of the buffer.
        unsafe {
            match GetDriveTypeW(wide(&root).as_ptr()) {
                NO_DRIVE => return None,
                // Asking the drive itself would wait for a computer that may be off.
                NETWORK_DRIVE => {
                    let mut length = about.len() as u32;
                    WNetGetConnectionW(wide(&root[..2]).as_ptr(), about.as_mut_ptr(), &mut length);
                }
                _ => {
                    let none = std::ptr::null_mut();
                    let length = about.len() as u32;
                    GetVolumeInformationW(wide(&root).as_ptr(), about.as_mut_ptr(), length, none, none, none, std::ptr::null_mut(), 0);
                }
            }
        }
        Some(Item { name: Some(format!("Δίσκος {letter}:")), overview: Some(text(&about)), ..item(&root) })
    };
    letters.filter_map(drive).collect()
}

/// Where to begin: the folders that the user has added, and the drives.
pub fn all(added: &[String], hidden: &BTreeSet<String>) -> Page {
    let place = |path: &String| Item { overview: Some(path.clone()), ..item(path) };
    let mine = added.iter().map(place).filter(|i| !is_hidden(i, hidden)).collect();
    let drives = drives().into_iter().filter(|i| !is_hidden(i, hidden)).collect();
    page(vec![section("Οι φάκελοί μου", mine), section("Υπολογιστής", drives)], None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn understands_what_is_typed() {
        let is = |typed: &str, path: &str| assert_eq!(clean(typed).as_deref(), Some(path), "{typed}");
        is(r"  \\nas\Ταινίες\ ", r"\\nas\Ταινίες");
        is("smb://nas/video/Παλιά", r"\\nas\video\Παλιά");
        is("//nas", r"\\nas");
        is("D:", r"D:\");
        is(r#""D:\Σειρές\""#, r"D:\Σειρές");
        is("file:///C:/x", r"C:\x");
        for bad in ["", "Ταινίες", r"\\", r"\Ταινίες", "http://nas/x", r"C:x", r"\\?\C:\x", "ααα"] {
            assert_eq!(clean(bad), None, "{bad}");
        }
    }

    #[test]
    fn knows_what_is_far_away() {
        for far in [r"\\nas\video\α.mkv", "http://nas/a.mkv"] {
            assert!(is_distant(far), "{far}");
        }
        let here = std::env::temp_dir().to_string_lossy().into_owned();
        for near in [&here, r"\\?\C:\α.mkv", "α.mkv", ""] {
            assert!(!is_distant(near), "{near}");
        }
    }

    #[test]
    fn names_places() {
        let names = [r"\\nas\video", r"D:\", r"D:\Α\Β"].map(|p| item(p).title().to_string());
        assert_eq!(names, ["video", "D:", "Β"]);
        assert!(only_server(r"\\nas") && !only_server(r"\\nas\video") && !only_server(r"D:\"));
        assert_eq!((size(1), size(1_610_612_736)), ("1 MB".into(), "1,5 GB".into()));
    }

    #[test]
    fn lists_folders_and_videos() {
        let dir = std::env::temp_dir().join(format!("kplayer-folders-{}", std::process::id()));
        for folder in ["Σειρά 10", "Σειρά 2", "Κρυφά", "VIDEO_TS"] {
            std::fs::create_dir_all(dir.join(folder)).unwrap();
        }
        for file in ["β.MKV", "α.rmvb", "α.srt"] {
            std::fs::write(dir.join(file), "x").unwrap();
        }
        let root = dir.to_string_lossy().into_owned();
        let hidden = BTreeSet::from([item(&format!("{root}\\κρυφά")).id]);
        let (found, gone) = (open(&root, &hidden), open(&format!("{root}\\λείπει"), &hidden));
        std::fs::remove_dir_all(&dir).unwrap();
        let titles: Vec<Vec<_>> = found.sections.iter().map(|s| s.items.iter().map(Item::title).collect()).collect();
        assert_eq!(titles, [vec!["Σειρά 2", "Σειρά 10"], vec![&*format!("kplayer-folders-{}", std::process::id()), "α", "β"]]);
        assert!(found.problem.is_none() && gone.sections.is_empty() && gone.problem.is_some());
    }
}
