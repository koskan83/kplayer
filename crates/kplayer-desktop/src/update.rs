//! Newer versions of the program: looked for on GitHub, downloaded, and installed when the user says so.

use crate::app::Msg;
use crate::store;
use kplayer_fetch::release::{self, RELEASES, WINDOWS};
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::time::Duration;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub enum Event {
    Status(String),
    /// The installer of this version is here.
    Ready(String, PathBuf),
    /// Ended without one, for this reason.
    Done(String),
}

#[derive(Default)]
pub struct Updates {
    stop: Arc<AtomicBool>,
    pub busy: bool,
    pub text: String,
    ready: Option<(String, PathBuf)>,
}

/// Development builds look by themselves only when they are pointed at a stand-in.
pub fn by_itself() -> bool {
    !cfg!(debug_assertions) || std::env::var_os("KPLAYER_RELEASES").is_some()
}

fn look(stop: &AtomicBool, send: &impl Fn(Event)) -> Result<Event, String> {
    let dir = store::data_dir().join("updates");
    let quick = kplayer_fetch::agent(Some(Duration::from_secs(30)));
    let found = release::newer(&quick, &store::address("KPLAYER_RELEASES", RELEASES), WINDOWS, VERSION)?;
    let Some(new) = found else {
        release::tidy(&dir, None);
        return Ok(Event::Done("Έχεις την τελευταία έκδοση.".into()));
    };
    let mut shown = u64::MAX;
    let file = new.fetch(&kplayer_fetch::agent(None), &dir, stop, |bytes| {
        let percent = bytes * 100 / new.size;
        if percent != shown {
            shown = percent;
            send(Event::Status(format!("Κατεβαίνει η έκδοση {}: {percent}%", new.version)));
        }
    })?;
    Ok(Event::Ready(new.version, file))
}

impl Updates {
    pub fn look(&mut self, tx: &Sender<Msg>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.text = "Έλεγχος…".into();
        let (stop, tx) = (self.stop.clone(), tx.clone());
        std::thread::spawn(move || {
            let send = |event| drop(tx.send(Msg::Update(event)));
            let result = look(&stop, &send);
            send(result.unwrap_or_else(|e| Event::Done(format!("Ο έλεγχος για νέα έκδοση δεν έγινε: {e}"))));
        });
    }

    pub fn note(&mut self, event: Event) {
        self.busy = matches!(event, Event::Status(_));
        self.text = match event {
            Event::Status(text) | Event::Done(text) => text,
            Event::Ready(version, file) => {
                let text = format!("Η έκδοση {version} κατέβηκε και είναι έτοιμη.");
                self.ready = Some((version, file));
                text
            }
        };
    }

    /// The version that can be installed, or nothing.
    pub fn version(&self) -> &str {
        self.ready.as_ref().map_or("", |r| &r.0)
    }

    /// Starts the installer, which waits for this program to end and then opens the new one.
    pub fn install(&mut self) -> bool {
        let Some((_, file)) = &self.ready else { return false };
        match Command::new(file).args(["/S", "/UPDATE"]).spawn() {
            Ok(_) => true,
            Err(e) => {
                self.text = format!("Δεν ξεκίνησε η εγκατάσταση: {e}");
                self.ready = None;
                false
            }
        }
    }
}

impl Drop for Updates {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_finished_download_can_be_installed() {
        let mut updates = Updates::default();
        updates.note(Event::Status("50%".into()));
        assert!(updates.busy && updates.version().is_empty() && !updates.install());
        updates.note(Event::Ready("0.9.0".into(), "no such file.exe".into()));
        assert_eq!((updates.busy, updates.version()), (false, "0.9.0"));
        // The file has gone: said, and not offered again.
        assert!(!updates.install());
        assert!(updates.version().is_empty() && updates.text.starts_with("Δεν ξεκίνησε"));
    }
}
