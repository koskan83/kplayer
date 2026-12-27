//! Tells Windows which files kplayer opens, so that it is offered under "Open with" and in the
//! default apps of the Settings. Only for this user; which program is the default stays their choice.

use crate::files::VIDEOS;
use std::path::Path;
use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegGetValueW, RegSetKeyValueW};
use windows_sys::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify};

const KIND: &str = "kplayer.video";
const CAPABILITIES: &str = r"Software\kplayer\Capabilities";

type Entry = (String, String, String);

/// Everything Windows wants to know: key, name and text. An empty name is the default value of the key.
fn entries(program: &Path) -> Vec<Entry> {
    let path = program.to_string_lossy();
    let file = program.file_name().unwrap_or_default().to_string_lossy();
    let app = format!(r"Software\Classes\Applications\{file}");
    let kind = format!(r"Software\Classes\{KIND}");
    let mut all: Vec<Entry> = Vec::new();
    let mut add = |key: &str, name: &str, text: &str| all.push((key.into(), name.into(), text.into()));
    for key in [&app, &kind] {
        add(&format!(r"{key}\shell\open"), "FriendlyAppName", "kplayer");
        add(&format!(r"{key}\shell\open\command"), "", &format!(r#""{path}" "%1""#));
        add(&format!(r"{key}\DefaultIcon"), "", &format!(r#""{path}",0"#));
    }
    add(&app, "FriendlyAppName", "kplayer");
    add(&kind, "", "Βίντεο");
    add(CAPABILITIES, "ApplicationName", "kplayer");
    add(CAPABILITIES, "ApplicationDescription", "Αναπαραγωγή βίντεο");
    for extension in VIDEOS {
        let dotted = format!(".{extension}");
        add(&format!(r"{app}\SupportedTypes"), &dotted, "");
        add(&format!(r"Software\Classes\{dotted}\OpenWithProgids"), KIND, "");
        add(&format!(r"{CAPABILITIES}\FileAssociations"), &dotted, KIND);
    }
    add(r"Software\RegisteredApplications", "kplayer", CAPABILITIES);
    all
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn is_there(key: &[u16], name: &[u16], text: &[u16]) -> bool {
    let mut found = vec![0u16; text.len()];
    let mut bytes = size_of_val(text) as u32;
    // SAFETY: the strings end in a zero, and `bytes` is the size of `found`.
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            found.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    result == ERROR_SUCCESS && found == text
}

/// Writes what is missing or was written by a copy of the program in another folder.
fn write(entries: &[Entry]) -> std::io::Result<bool> {
    let mut changed = false;
    for (key, name, text) in entries {
        let (key, name, text) = (wide(key), wide(name), wide(text));
        if is_there(&key, &name, &text) {
            continue;
        }
        // SAFETY: the strings end in a zero and the size is that of the text.
        let result = unsafe {
            let size = size_of_val(text.as_slice()) as u32;
            RegSetKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), REG_SZ, text.as_ptr().cast(), size)
        };
        if result != ERROR_SUCCESS {
            return Err(std::io::Error::from_raw_os_error(result as i32));
        }
        changed = true;
    }
    Ok(changed)
}

/// Development builds and trials with a folder of their own must not take the place of the real program.
pub fn register() {
    if cfg!(debug_assertions) || std::env::var_os("KPLAYER_CONFIG_DIR").is_some() {
        return;
    }
    match std::env::current_exe().and_then(|program| write(&entries(&program))) {
        // SAFETY: this event takes no items.
        Ok(true) => unsafe {
            SHChangeNotify(SHCNE_ASSOCCHANGED as _, SHCNF_IDLIST, std::ptr::null(), std::ptr::null());
        },
        Ok(false) => {}
        Err(e) => eprintln!("not offered for video files: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_video_is_offered() {
        let all = entries(Path::new(r"D:\Τα προγράμματα\kplayer-desktop.exe"));
        let has = |key: &str, name: &str, text: &str| all.contains(&(key.into(), name.into(), text.into()));
        let command = r#""D:\Τα προγράμματα\kplayer-desktop.exe" "%1""#;
        assert!(has(r"Software\Classes\kplayer.video\shell\open\command", "", command));
        assert!(has(r"Software\Classes\Applications\kplayer-desktop.exe\shell\open\command", "", command));
        for extension in VIDEOS {
            assert!(has(&format!(r"Software\Classes\.{extension}\OpenWithProgids"), KIND, ""));
        }
    }
}
