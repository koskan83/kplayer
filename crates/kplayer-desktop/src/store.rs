//! What is remembered between runs. The access token lives in Windows Credential Manager,
//! everything else in a small JSON file.

use kplayer_jellyfin::Session;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::hash::{BuildHasher, RandomState};
use std::path::PathBuf;

const SERVICE: &str = "kplayer";
/// Small, cheap and free of charge within limits. Can be changed next to the key.
const GEMINI_MODEL: &str = "gemini-3.1-flash-lite";

#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub device_id: String,
    pub server: String,
    pub user_id: String,
    pub user_name: String,
    /// The account at plex.tv.
    pub plex_id: String,
    pub plex_name: String,
    /// Subtitle size; 1 is normal.
    pub sub_scale: f64,
    pub gemini_model: String,
    /// 0 to 100.
    pub volume: f64,
    pub window: Option<Place>,
    pub maximized: bool,
    /// Where videos are saved; empty for the usual folder of Windows.
    pub downloads: String,
}

/// Where the window is when it does not fill the screen, in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Place {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self::parse("")
    }
}

fn config_dir() -> Option<PathBuf> {
    let dir = match std::env::var_os("KPLAYER_CONFIG_DIR") {
        Some(dir) => PathBuf::from(dir),
        None => PathBuf::from(std::env::var_os("APPDATA")?).join("kplayer"),
    };
    Some(dir)
}

fn file() -> Option<PathBuf> {
    Some(config_dir()?.join("settings.json"))
}

/// Where local videos were left.
pub fn files_file() -> Option<PathBuf> {
    Some(config_dir()?.join("files.json"))
}

/// Large files that can be made again: the local model and finished translations.
pub fn data_dir() -> PathBuf {
    let test = std::env::var_os("KPLAYER_CONFIG_DIR").map(PathBuf::from);
    test.or_else(|| Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("kplayer"))).unwrap_or_default()
}

pub fn model_dir() -> PathBuf {
    data_dir().join("models").join("opus-mt-tc-big-en-el")
}

/// The address of a service. Development builds can be pointed at a stand-in.
pub fn address(variable: &str, normal: &str) -> String {
    let other = std::env::var(variable).ok().filter(|_| cfg!(debug_assertions));
    other.unwrap_or_else(|| normal.into())
}

fn gemini_entry() -> keyring::Result<keyring::Entry> {
    keyring::Entry::new(SERVICE, "gemini-key")
}

pub fn gemini_key() -> Option<String> {
    gemini_entry().and_then(|e| e.get_password()).ok()
}

pub fn save_gemini_key(key: &str) -> keyring::Result<()> {
    gemini_entry()?.set_password(key)
}

pub fn forget_gemini_key() {
    let _ = gemini_entry().and_then(|e| e.delete_credential());
}

/// Whole tenths, so that repeated steps do not gather rounding errors.
pub fn clamp_scale(scale: f64) -> f64 {
    (scale.clamp(0.5, 3.0) * 10.0).round() / 10.0
}

/// Only what can stand in an address; an empty name gives the usual model.
pub fn model_name(text: &str) -> String {
    let name = text.trim().trim_start_matches("models/");
    let good = !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || "-._".contains(c));
    if good { name.into() } else { GEMINI_MODEL.into() }
}

fn random_id() -> String {
    // RandomState is seeded from the operating system.
    let part = || RandomState::new().hash_one(std::time::SystemTime::now());
    format!("{:016x}{:016x}", part(), part())
}

impl Settings {
    fn parse(text: &str) -> Self {
        let v: Value = serde_json::from_str(text).unwrap_or_default();
        let get = |k: &str| v[k].as_str().unwrap_or("").to_string();
        Settings {
            device_id: get("device_id"), server: get("server"), user_id: get("user_id"), user_name: get("user_name"),
            plex_id: get("plex_id"), plex_name: get("plex_name"),
            sub_scale: v["sub_scale"].as_f64().map_or(1.0, clamp_scale),
            gemini_model: model_name(&get("gemini_model")),
            volume: v["volume"].as_f64().map_or(100.0, |v| v.clamp(0.0, 100.0)),
            window: Place::deserialize(&v["window"]).ok().filter(|p| p.width > 0 && p.height > 0),
            maximized: v["maximized"].as_bool().unwrap_or(false),
            downloads: get("downloads"),
        }
    }

    pub fn load() -> Self {
        let text = file().and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default();
        let mut settings = Self::parse(&text);
        if settings.device_id.is_empty() {
            settings.device_id = random_id();
            settings.save();
        }
        settings
    }

    pub fn save(&self) {
        let text = json!({
            "device_id": self.device_id, "server": self.server,
            "user_id": self.user_id, "user_name": self.user_name,
            "plex_id": self.plex_id, "plex_name": self.plex_name,
            "sub_scale": self.sub_scale, "gemini_model": self.gemini_model,
            "volume": self.volume, "window": self.window, "maximized": self.maximized,
            "downloads": self.downloads,
        });
        let result = file().ok_or_else(|| std::io::Error::other("no APPDATA")).and_then(|f| {
            std::fs::create_dir_all(f.parent().unwrap())?;
            std::fs::write(f, format!("{text:#}"))
        });
        if let Err(e) = result {
            eprintln!("settings not saved: {e}");
        }
    }

    fn token_entry(&self) -> keyring::Result<keyring::Entry> {
        keyring::Entry::new(SERVICE, &format!("{} {}", self.user_id, self.server))
    }

    pub fn session(&self) -> Option<Session> {
        if self.server.is_empty() || self.user_id.is_empty() {
            return None;
        }
        let token = self.token_entry().and_then(|e| e.get_password()).ok()?;
        Some(Session { user_id: self.user_id.clone(), user_name: self.user_name.clone(), token })
    }

    pub fn remember(&mut self, server: &str, session: &Session) {
        self.server = server.into();
        self.user_id = session.user_id.clone();
        self.user_name = session.user_name.clone();
        if let Err(e) = self.token_entry().and_then(|e| e.set_password(&session.token)) {
            eprintln!("token not saved: {e}");
        }
        self.save();
    }

    fn plex_entry(&self) -> keyring::Result<keyring::Entry> {
        keyring::Entry::new(SERVICE, &format!("plex {}", self.plex_id))
    }

    pub fn plex_session(&self) -> Option<Session> {
        if self.plex_id.is_empty() {
            return None;
        }
        let token = self.plex_entry().and_then(|e| e.get_password()).ok()?;
        Some(Session { user_id: self.plex_id.clone(), user_name: self.plex_name.clone(), token })
    }

    pub fn remember_plex(&mut self, session: &Session) {
        self.plex_id = session.user_id.clone();
        self.plex_name = session.user_name.clone();
        if let Err(e) = self.plex_entry().and_then(|e| e.set_password(&session.token)) {
            eprintln!("token not saved: {e}");
        }
        self.save();
    }

    pub fn forget_plex(&mut self) {
        if !self.plex_id.is_empty() {
            let _ = self.plex_entry().and_then(|e| e.delete_credential());
        }
        self.plex_id.clear();
        self.plex_name.clear();
        self.save();
    }

    /// Forgets the sign-in but keeps the server address.
    pub fn forget(&mut self) {
        if !self.user_id.is_empty() {
            let _ = self.token_entry().and_then(|e| e.delete_credential());
        }
        self.user_id.clear();
        self.user_name.clear();
        self.save();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn damaged_file_gives_defaults() {
        assert_eq!(Settings::parse("{oops"), Settings::default());
        assert_eq!(Settings::parse(r#"{"server":"http://nas"}"#).server, "http://nas");
    }

    #[test]
    fn subtitle_size_stays_sensible() {
        assert_eq!(Settings::parse("{}").sub_scale, 1.0);
        assert_eq!(Settings::parse(r#"{"sub_scale":1.4}"#).sub_scale, 1.4);
        assert_eq!(Settings::parse(r#"{"sub_scale":99}"#).sub_scale, 3.0);
        assert_eq!(clamp_scale(1.1 + 0.1), 1.2);
    }

    #[test]
    fn window_and_volume_stay_sensible() {
        let read = Settings::parse(r#"{"volume":250,"window":{"x":-5,"y":10,"width":800,"height":600}}"#);
        assert_eq!((read.volume, read.window), (100.0, Some(Place { x: -5, y: 10, width: 800, height: 600 })));
        assert_eq!(Settings::parse(r#"{"window":{"x":1}}"#).window, None);
        assert_eq!(Settings::parse("{}").volume, 100.0);
    }

    #[test]
    fn model_names_fit_in_an_address() {
        assert_eq!(model_name(" models/gemini-9.1-pro "), "gemini-9.1-pro");
        assert_eq!(model_name("../x?y"), GEMINI_MODEL);
        assert_eq!(Settings::parse("{}").gemini_model, GEMINI_MODEL);
    }

    #[test]
    fn ids_differ() {
        assert_ne!(random_id(), random_id());
        assert_eq!(random_id().len(), 32);
    }
}
