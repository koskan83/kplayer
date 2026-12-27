//! Blocking client for the parts of plex.tv and of Plex Media Server that the player uses.
//! It describes everything with the types of the Jellyfin client, so that the rest of the
//! program need not know where something comes from.

mod account;
mod parse;
mod remote;

pub use account::{Account, Found, PLEX_TV, Pin};
pub use remote::RemoteFile;

use kplayer_jellyfin::{
    Device, Error, ImageRef, Item, Report, Result, Stream, Subtitle, Trickplay, TrickplayInfo, header_safe,
};
use parse::{list, number, text};
use serde_json::Value;
use std::collections::HashSet;
use std::time::Duration;
use ureq::tls::{RootCerts, TlsConfig};

/// What the ids of everything from Plex begin with.
pub const ID: &str = "plex:";
const MAX_JSON: u64 = 64 * 1024 * 1024;
const MAX_FILE: u64 = 20 * 1024 * 1024;
/// Items asked for at a time.
const PAGE: usize = 1000;
/// Preview pictures are fetched one by one, for moments this many milliseconds apart.
const PREVIEW_EVERY: u32 = 5000;

const MOVIE: &str = "1";
const SHOW: &str = "2";
const EPISODE: &str = "4";

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(5)))
        .timeout_global(Some(Duration::from_secs(30)))
        .http_status_as_error(false)
        // Following one could hand the token to another server.
        .max_redirects(0)
        .tls_config(TlsConfig::builder().root_certs(RootCerts::PlatformVerifier).build())
        .build()
        .into()
}

fn headers(device: &Device, token: Option<&str>) -> Vec<(&'static str, String)> {
    let mut all = vec![
        ("Accept", "application/json".to_string()),
        ("X-Plex-Product", "kplayer".into()),
        ("X-Plex-Version", env!("CARGO_PKG_VERSION").into()),
        ("X-Plex-Platform", if cfg!(target_os = "android") { "Android" } else { "Windows" }.into()),
        ("X-Plex-Device", if cfg!(target_os = "android") { "Phone" } else { "PC" }.into()),
        ("X-Plex-Device-Name", header_safe(&device.name)),
        ("X-Plex-Client-Identifier", header_safe(&device.id)),
    ];
    all.extend(token.map(|t| ("X-Plex-Token", header_safe(t))));
    all
}

fn check(response: &ureq::http::Response<ureq::Body>) -> Result<()> {
    match response.status().as_u16() {
        200..=299 => Ok(()),
        401 => Err(Error::Unauthorized),
        code => Err(Error::Status(code)),
    }
}

fn read(mut response: ureq::http::Response<ureq::Body>) -> Result<Value> {
    check(&response)?;
    Ok(response.body_mut().with_config().limit(MAX_JSON).read_json()?)
}

/// A Plex Media Server that answers, with the right to use it.
#[derive(Clone)]
pub struct Client {
    agent: ureq::Agent,
    device: Device,
    url: String,
    token: String,
    /// The server's own identifier, which is part of the id of everything it has.
    machine: String,
    pub name: String,
}

impl Client {
    /// Whether something with this id is on this server.
    pub fn owns(&self, id: &str) -> bool {
        self.key(id).is_some()
    }

    fn key<'a>(&self, id: &'a str) -> Option<&'a str> {
        id.strip_prefix(ID)?.strip_prefix(self.machine.as_str())?.strip_prefix(':')
    }

    fn own_key<'a>(&self, id: &'a str) -> Result<&'a str> {
        self.key(id).ok_or(Error::Status(404))
    }

    fn request(&self, path: &str) -> ureq::RequestBuilder<ureq::typestate::WithoutBody> {
        let request = self.agent.get(format!("{}{path}", self.url));
        headers(&self.device, Some(&self.token)).into_iter().fold(request, |r, (k, v)| r.header(k, v))
    }

    fn get(&self, path: &str, query: &[(&str, &str)]) -> Result<Value> {
        let mut answer = read(self.request(path).query_pairs(query.iter().copied()).call()?)?;
        Ok(answer["MediaContainer"].take())
    }

    fn bytes(&self, path: &str, query: &[(&str, &str)]) -> Result<Vec<u8>> {
        let mut response = self.request(path).query_pairs(query.iter().copied()).call()?;
        check(&response)?;
        Ok(response.body_mut().with_config().limit(MAX_FILE).read_to_vec()?)
    }

    fn items(&self, path: &str, query: &[(&str, &str)]) -> Result<Vec<Item>> {
        Ok(self.metadata(&self.get(path, query)?))
    }

    fn metadata(&self, container: &Value) -> Vec<Item> {
        list(container, "Metadata").iter().filter_map(|m| parse::item(&self.machine, m)).collect()
    }

    /// Everything of a long list, some at a time.
    fn all(&self, path: &str, query: &[(&str, &str)]) -> Result<Vec<Item>> {
        let (mut items, mut start) = (Vec::new(), 0);
        loop {
            let (from, size) = (start.to_string(), PAGE.to_string());
            let mut part = query.to_vec();
            part.extend([("X-Plex-Container-Start", from.as_str()), ("X-Plex-Container-Size", size.as_str())]);
            let container = self.get(path, &part)?;
            let got = list(&container, "Metadata").len();
            items.extend(self.metadata(&container));
            start += got;
            // Without a total the server has sent everything at once.
            if got == 0 || number(&container, "totalSize").is_none_or(|total| start as i64 >= total) {
                return Ok(items);
            }
        }
    }

    /// The libraries with videos.
    pub fn views(&self) -> Result<Vec<Item>> {
        let container = self.get("/library/sections", &[])?;
        Ok(list(&container, "Directory").iter().filter_map(|d| parse::section(&self.machine, d)).collect())
    }

    /// What was begun, and the episodes that come next, mixed.
    fn continue_watching(&self) -> Result<Vec<Item>> {
        match self.items("/hubs/continueWatching/items", &[]) {
            Err(Error::Status(404)) => self.items("/library/onDeck", &[]),
            other => other,
        }
    }

    /// Without what is in some libraries, or in one that cannot be told.
    fn except(&self, mut items: Vec<Item>, hidden: &[String]) -> Vec<Item> {
        if !hidden.is_empty() {
            items.retain(|i| {
                let library = i.library.clone().or_else(|| self.item(&i.id).ok()?.library);
                library.is_some_and(|l| !hidden.contains(&l))
            });
        }
        items
    }

    pub fn resume(&self, hidden: &[String]) -> Result<Vec<Item>> {
        let begun = self.continue_watching()?.into_iter().filter(|i| i.resume_position() > 0.0).collect();
        Ok(self.except(begun, hidden))
    }

    pub fn next_up(&self, hidden: &[String]) -> Result<Vec<Item>> {
        let next = self.continue_watching()?.into_iter().filter(|i| i.resume_position() <= 0.0).collect();
        Ok(self.except(next, hidden))
    }

    pub fn latest(&self, view: &Item) -> Result<Vec<Item>> {
        let path = format!("{}/all", self.section_path(view)?);
        let newest = |kind, size| {
            let query = [("type", kind), ("sort", "addedAt:desc"), ("X-Plex-Container-Start", "0"), ("X-Plex-Container-Size", size)];
            self.items(&path, &query)
        };
        if view.collection_type.as_deref() != Some("tvshows") {
            return newest(MOVIE, "20");
        }
        // Series with new episodes, not only new series.
        let mut seen = HashSet::new();
        let series = newest(EPISODE, "100")?.into_iter().filter_map(|e| parse::series_of(&e));
        Ok(series.filter(|s| seen.insert(s.id.clone())).take(20).collect())
    }

    fn section_path(&self, view: &Item) -> Result<String> {
        let section = self.own_key(&view.id)?.strip_prefix(parse::SECTION).ok_or(Error::Status(404))?;
        Ok(format!("/library/sections/{section}"))
    }

    pub fn children(&self, parent: &Item) -> Result<Vec<Item>> {
        if let Ok(section) = self.section_path(parent) {
            let kind = if parent.collection_type.as_deref() == Some("tvshows") { SHOW } else { MOVIE };
            return self.all(&format!("{section}/all"), &[("type", kind), ("sort", "titleSort")]);
        }
        self.all(&format!("/library/metadata/{}/children", self.own_key(&parent.id)?), &[])
    }

    pub fn search(&self, term: &str, hidden: &[String]) -> Result<Vec<Item>> {
        let container = self.get("/hubs/search", &[("query", term), ("limit", "50")])?;
        let hubs = list(&container, "Hub").iter();
        let videos = hubs.filter(|h| matches!(text(h, "type").as_deref(), Some("movie" | "show" | "episode")));
        Ok(self.except(videos.flat_map(|h| self.metadata(h)).collect(), hidden))
    }

    fn details(&self, id: &str) -> Result<Value> {
        let mut container = self.get(&format!("/library/metadata/{}", self.own_key(id)?), &[])?;
        container["Metadata"].get_mut(0).map(Value::take).ok_or(Error::Status(404))
    }

    pub fn item(&self, id: &str) -> Result<Item> {
        parse::item(&self.machine, &self.details(id)?).ok_or(Error::Status(404))
    }

    /// All episodes of a series, in order, with the specials last.
    pub fn episodes(&self, series: &str) -> Result<Vec<Item>> {
        let mut episodes = self.all(&format!("/library/metadata/{}/allLeaves", self.own_key(series)?), &[])?;
        episodes.sort_by_key(|e| (e.parent_index_number == Some(0), e.parent_index_number, e.index_number));
        Ok(episodes)
    }

    pub fn next_episode(&self, item: &Item) -> Result<Option<Item>> {
        let Some(series) = item.series_id.as_deref().filter(|_| item.kind == "Episode") else { return Ok(None) };
        let rest = self.episodes(series)?.into_iter().skip_while(|e| e.id != item.id).collect();
        Ok(item.next_in(rest))
    }

    /// Where preview pictures are, if the server has made any for this file.
    pub fn previews(&self, id: &str, part: &str) -> Result<Option<Trickplay>> {
        let item = self.details(id)?;
        let mut parts = list(&item, "Media").iter().flat_map(|m| list(m, "Part"));
        let ready = parts.any(|p| text(p, "id").as_deref() == Some(part) && text(p, "indexes").is_some_and(|i| i.contains("sd")));
        let length = number(&item, "duration").unwrap_or(0).max(0) as u32;
        // Every picture is a sheet of its own; its size is known only when it is there.
        let info = TrickplayInfo {
            width: 1,
            height: 1,
            tile_width: 1,
            tile_height: 1,
            thumbnail_count: length / PREVIEW_EVERY + 1,
            interval: PREVIEW_EVERY,
        };
        Ok((ready && length > 0).then(|| Trickplay { item_id: id.into(), media_source_id: part.into(), info }))
    }

    pub fn preview(&self, t: &Trickplay, n: u32) -> Result<Vec<u8>> {
        let at = u64::from(n) * u64::from(t.info.interval);
        self.bytes(&format!("/library/parts/{}/indexes/sd/{at}", t.media_source_id), &[])
    }

    /// At most this wide, whatever its shape.
    pub fn image(&self, image: &ImageRef, width: u32) -> Result<Vec<u8>> {
        let (w, h) = (width.to_string(), (width * 3 / 2).to_string());
        let query = [("url", image.tag.as_str()), ("width", &w), ("height", &h), ("minSize", "0"), ("upscale", "0"), ("format", "jpeg")];
        self.bytes("/photo/:/transcode", &query)
    }

    /// The text of a subtitle; `url` comes from a `Stream`.
    pub fn subtitle(&self, url: &str) -> Result<Vec<u8>> {
        self.bytes(self.own_path(url)?, &[])
    }

    /// The token goes nowhere else.
    fn own_path<'a>(&self, url: &'a str) -> Result<&'a str> {
        url.strip_prefix(self.url.as_str()).filter(|p| p.starts_with('/')).ok_or(Error::Status(404))
    }

    /// A file of the server, for reading without playing it.
    pub fn open(&self, url: &str) -> Result<RemoteFile> {
        self.own_path(url)?;
        RemoteFile::open(url.into(), headers(&self.device, Some(&self.token)))
    }

    /// Headers mpv must send with every request for media.
    pub fn media_header(&self) -> String {
        format!("X-Plex-Token: {},X-Plex-Client-Identifier: {}", header_safe(&self.token), header_safe(&self.device.id))
    }

    /// Resolves an item to its original, untranscoded file.
    pub fn stream(&self, item_id: &str) -> Result<Stream> {
        let item = self.details(item_id)?;
        let part = list(&item, "Media").iter().find_map(|m| list(m, "Part").first()).ok_or(Error::Status(404))?;
        let key = text(part, "key").ok_or(Error::Status(404))?;
        let subs = list(part, "Stream").iter().filter(|s| number(s, "streamType") == Some(3));
        // Only files beside the video have an address of their own.
        let (files, embedded): (Vec<_>, Vec<_>) = subs.partition(|s| text(s, "key").is_some());
        let language = |s: &Value| text(s, "languageCode").or_else(|| text(s, "languageTag")).unwrap_or_default();
        Ok(Stream {
            url: format!("{}{key}", self.url),
            item_id: item_id.into(),
            media_source_id: text(part, "id").unwrap_or_default(),
            play_session_id: String::new(),
            subtitles: files
                .iter()
                .map(|s| Subtitle {
                    url: format!("{}{}", self.url, text(s, "key").unwrap_or_default()),
                    title: text(s, "displayTitle").unwrap_or_default(),
                    language: language(s),
                })
                .collect(),
            embedded_languages: embedded.iter().map(|s| language(s)).filter(|l| !l.is_empty()).collect(),
            embedded: Vec::new(),
            duration: number(&item, "duration").unwrap_or(0) as f64 / 1000.0,
        })
    }

    pub fn report(&self, stream: &Stream, report: Report, seconds: f64, paused: bool) -> Result<()> {
        let key = self.own_key(&stream.item_id)?;
        let state = match report {
            Report::Stopped => "stopped",
            _ if paused => "paused",
            _ => "playing",
        };
        let ms = |s: f64| ((s.max(0.0) * 1000.0) as i64).to_string();
        let (path, time, duration) = (format!("/library/metadata/{key}"), ms(seconds), ms(stream.duration));
        let query = [("ratingKey", key), ("key", &path), ("state", state), ("time", &time), ("duration", &duration)];
        let request = self.agent.post(format!("{}/:/timeline", self.url)).query_pairs(query);
        let request = headers(&self.device, Some(&self.token)).into_iter().fold(request, |r, (k, v)| r.header(k, v));
        match check(&request.send_empty()?) {
            // Older servers know it only as GET.
            Err(Error::Status(404 | 405)) => check(&self.request("/:/timeline").query_pairs(query).call()?),
            other => other,
        }
    }
}
