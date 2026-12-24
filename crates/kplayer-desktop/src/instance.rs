//! One window for everything: a second start hands its file to the first and ends.

use crate::app::Msg;
use crate::store;
use std::fs::{File, OpenOptions};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{Read, Write};
use std::os::windows::io::FromRawHandle;
use std::sync::mpsc::Sender;
use std::time::Duration;
use windows_sys::Win32::Foundation::{ERROR_PIPE_BUSY, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_INBOUND};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};

/// Longer than any path.
const LONGEST: u32 = 1 << 17;

/// Different for every user, and for tests with their own folder.
pub fn address() -> String {
    let mut hasher = DefaultHasher::new();
    store::data_dir().hash(&mut hasher);
    format!(r"\\.\pipe\kplayer-{:016x}", hasher.finish())
}

/// Gives the file, or just the wish to be seen, to a window that is already open.
pub fn hand_over(address: &str, file: &str) -> bool {
    for _ in 0..40 {
        match OpenOptions::new().write(true).open(address) {
            Ok(mut pipe) => {
                // Only the program that was just started may let another one come forward.
                unsafe { AllowSetForegroundWindow(ASFW_ANY) };
                return pipe.write_all(file.as_bytes()).is_ok();
            }
            // It is listening to someone else.
            Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) => std::thread::sleep(Duration::from_millis(50)),
            Err(_) => return false,
        }
    }
    false
}

/// Listens for later starts, for as long as the program runs.
pub fn listen(address: &str, tx: Sender<Msg>) {
    let name: Vec<u16> = address.encode_utf16().chain([0]).collect();
    // SAFETY: the name ends in a zero and lives through the call.
    let handle = unsafe {
        CreateNamedPipeW(
            name.as_ptr(),
            PIPE_ACCESS_INBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_TYPE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            0,
            LONGEST,
            0,
            std::ptr::null(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return eprintln!("later starts will open their own window: {}", std::io::Error::last_os_error());
    }
    // SAFETY: the handle is valid and belongs to nobody else.
    let pipe = unsafe { File::from_raw_handle(handle) };
    let raw = handle as usize;
    std::thread::spawn(move || {
        loop {
            // It also "fails" when somebody was quicker than us; reading tells.
            unsafe { ConnectNamedPipe(raw as _, std::ptr::null_mut()) };
            let mut text = Vec::new();
            let read = (&pipe).take(u64::from(LONGEST)).read_to_end(&mut text);
            unsafe { DisconnectNamedPipe(raw as _) };
            if read.is_err() {
                std::thread::sleep(Duration::from_millis(100));
                continue;
            }
            let file = String::from_utf8_lossy(&text).into_owned();
            if tx.send(Msg::Raise).is_err() || !file.is_empty() && tx.send(Msg::OpenFile(file)).is_err() {
                return;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    #[test]
    fn hands_files_to_the_first_window() {
        let address = format!(r"\\.\pipe\kplayer-test-{}", std::process::id());
        assert!(!hand_over(&address, "nobody"));
        let (tx, rx) = channel();
        listen(&address, tx);
        let wait = Duration::from_secs(5);
        for file in [r"D:\Ταινίες\α.mkv", r"D:\b.mkv"] {
            assert!(hand_over(&address, file));
            assert!(matches!(rx.recv_timeout(wait), Ok(Msg::Raise)));
            assert!(matches!(rx.recv_timeout(wait), Ok(Msg::OpenFile(f)) if f == file));
        }
        // Started without a file.
        assert!(hand_over(&address, ""));
        assert!(matches!(rx.recv_timeout(wait), Ok(Msg::Raise)));
    }
}
