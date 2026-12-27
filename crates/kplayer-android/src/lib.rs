//! What the Android app shares with the desktop: servers, library pages and translation.
//! Kotlin sends a request as JSON, `{"op": …}`, and gets `{"ok": …}` or `{"error": "…"}`.

mod api;
mod extras;
mod files;
#[allow(dead_code)]
mod folders;
mod home;
#[cfg(target_os = "android")]
mod jni_glue;
#[allow(dead_code)]
#[path = "../../kplayer-desktop/src/pages.rs"]
mod pages;
#[allow(dead_code)]
#[path = "../../kplayer-desktop/src/sources.rs"]
mod sources;
mod translation;
#[allow(dead_code)]
mod web;

pub use api::App;
