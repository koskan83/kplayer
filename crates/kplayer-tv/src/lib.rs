//! Free television channels, from public lists of addresses and from lists of the user.

mod greek;
mod lists;
mod m3u;

pub use lists::{BuiltIn, built_in};

use kplayer_fetch::agent;
use std::io::Read;
use std::net::{TcpStream, ToSocketAddrs};
use std::path::Path;
use std::time::Duration;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Channel {
    /// Stays the same between runs, for the favourites.
    pub id: String,
    pub name: String,
    /// In Greek, for the user: "Εθνικά", "Ειδήσεις", …
    pub group: String,
    /// Address of a picture, or empty.
    pub logo: String,
    pub url: String,
    /// What the server of the stream wants to be told, or empty.
    pub user_agent: String,
    pub referrer: String,
    /// "1080p", or empty.
    pub quality: String,
    /// Only plays in its own country.
    pub geo_blocked: bool,
    /// Does not broadcast all day.
    pub part_time: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Answer {
    /// The national channels first, then by group and name, then those from abroad and of the user.
    pub channels: Vec<Channel>,
    /// Lists that could not be read, in words for the user.
    pub problems: Vec<String>,
}

/// The built-in lists (Greece, Cyprus, and large channels from abroad) and those of the user: addresses or files, m3u or m3u8.
/// `cache` is a folder: lists are kept there for a day, and longer when there is no internet. Blocks.
pub fn channels(own_lists: &[String], cache: &Path, refresh: bool) -> Answer {
    channels_from(&built_in(), own_lists, cache, refresh)
}

/// `channels`, with other built-in lists.
pub fn channels_from(built_in: &[BuiltIn], own_lists: &[String], cache: &Path, refresh: bool) -> Answer {
    lists::all(built_in, own_lists, cache, refresh)
}

const PATIENCE: Duration = Duration::from_secs(6);
const ME: &str = "kplayer/0.5";

/// Whether the stream answers now. Blocks for a few seconds at most.
pub fn answers(channel: &Channel) -> bool {
    let Some((scheme, rest)) = channel.url.split_once("://") else { return false };
    match scheme.to_ascii_lowercase().as_str() {
        "http" | "https" => plays(channel),
        // Nothing answers there before it is played.
        "udp" => true,
        scheme => is_open(rest, if scheme == "rtmp" { 1935 } else { 554 }),
    }
}

fn is_open(rest: &str, port: u16) -> bool {
    let host = rest.split(['/', '?']).next().unwrap_or("");
    let host = host.rsplit('@').next().unwrap_or(host);
    let address = if host.contains(':') { host.to_string() } else { format!("{host}:{port}") };
    let first = address.to_socket_addrs().ok().and_then(|mut a| a.next());
    first.is_some_and(|a| TcpStream::connect_timeout(&a, PATIENCE).is_ok())
}

fn plays(channel: &Channel) -> bool {
    let agent = agent(Some(PATIENCE));
    let user_agent = if channel.user_agent.is_empty() { ME } else { &channel.user_agent };
    let mut request = agent.get(&channel.url).header("User-Agent", user_agent);
    if !channel.referrer.is_empty() {
        request = request.header("Referer", &channel.referrer);
    }
    let Ok(mut response) = request.call() else { return false };
    if !response.status().is_success() {
        return false;
    }
    let kind = response.headers().get("content-type").and_then(|t| t.to_str().ok()).unwrap_or("").to_ascii_lowercase();
    // A live stream never ends: its beginning is enough.
    let mut start = Vec::new();
    let mut body = response.body_mut().as_reader().take(1024);
    let mut buffer = [0; 1024];
    while let Ok(n @ 1..) = body.read(&mut buffer) {
        start.extend_from_slice(&buffer[..n]);
    }
    is_stream(&start, &kind)
}

/// Some servers say "all is well" and send a page instead.
fn is_stream(start: &[u8], kind: &str) -> bool {
    let text = String::from_utf8_lossy(start);
    let text = text.trim_start_matches('\u{FEFF}').trim_start();
    text.starts_with("#EXTM3U")
        || text.contains("<MPD")
        // An MPEG transport stream.
        || (start.first() == Some(&0x47) && start.get(188).is_none_or(|b| *b == 0x47))
        || (!start.is_empty() && (kind.starts_with("video/") || kind.starts_with("audio/")) && !kind.contains("mpegurl"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_streams_from_pages() {
        assert!(is_stream(b"#EXTM3U\n#EXT-X-VERSION:3", "text/plain"));
        assert!(is_stream(b"<?xml version=\"1.0\"?>\n<MPD xmlns=\"\">", "application/dash+xml"));
        assert!(is_stream(&[0x47; 200], ""));
        assert!(is_stream(b"\x00\x01", "video/mp4"));
        assert!(!is_stream(b"<html>Gone</html>", "text/html"));
        assert!(!is_stream(b"", "video/mp2t"));
        assert!(!is_stream(b"error", "application/vnd.apple.mpegurl"));
    }
}
