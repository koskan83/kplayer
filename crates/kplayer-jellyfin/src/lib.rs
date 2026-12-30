//! Blocking client for the parts of the Jellyfin 12 API that the player uses.

mod types;

pub use types::*;

use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::time::Duration;
use ureq::ResponseExt;
use ureq::tls::{RootCerts, TlsConfig};

const PUBLIC_INFO: &str = "/System/Info/Public";
const MAX_JSON: u64 = 64 * 1024 * 1024;
const SUBTITLE_TIMEOUT: Duration = Duration::from_secs(600);
const MAX_IMAGE: u64 = 20 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    /// The token is missing, expired or revoked, or the password is wrong.
    Unauthorized,
    Status(u16),
    Network(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Unauthorized => f.write_str("ο server αρνήθηκε τη σύνδεση"),
            Error::Status(code) => write!(f, "ο server απάντησε με σφάλμα {code}"),
            Error::Network(e) => write!(f, "πρόβλημα δικτύου: {e}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<ureq::Error> for Error {
    fn from(e: ureq::Error) -> Self {
        Error::Network(e.to_string())
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// How this installation introduces itself to the server.
#[derive(Debug, Clone)]
pub struct Device {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Session {
    pub user_id: String,
    pub user_name: String,
    pub token: String,
}

/// A server that answered, before anyone has signed in.
#[derive(Clone)]
pub struct Server {
    agent: ureq::Agent,
    device: Device,
    pub url: String,
    pub name: String,
    pub version: String,
}

/// Addresses to try for what the user typed, in order.
pub fn candidate_urls(input: &str) -> Vec<String> {
    let input = input.trim().trim_end_matches('/');
    if input.is_empty() {
        return Vec::new();
    }
    if input.contains("://") {
        return vec![input.to_string()];
    }
    let host = input.split('/').next().unwrap_or(input);
    let mut urls = vec![format!("https://{input}"), format!("http://{input}")];
    if !host.contains(':') {
        let path = &input[host.len()..];
        urls.insert(1, format!("http://{host}:8096{path}"));
    }
    urls
}

/// Header values are quoted; drop what would break out of the quotes.
pub fn header_safe(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_graphic() && *c != '"' && *c != ',' || *c == ' ').collect()
}

/// In what format to ask for a subtitle file. The server sends pictures as they are, and writes
/// text only in some formats; for any other it would answer with an error.
fn subtitle_format(codec: Option<&str>) -> &str {
    match codec {
        Some(c) if ["ass", "ssa", "vtt", "webvtt", "ttml"].iter().any(|k| c.eq_ignore_ascii_case(k)) => c,
        Some(c) if ["pgs", "sup", "dvdsub", "dvd_sub", "dvbsub", "dvb_sub", "vobsub"].iter().any(|k| c.to_ascii_lowercase().contains(k)) => c,
        _ => "srt",
    }
}

fn read<T: DeserializeOwned>(mut response: ureq::http::Response<ureq::Body>) -> Result<T> {
    check(&response)?;
    Ok(response.body_mut().with_config().limit(MAX_JSON).read_json()?)
}

fn check(response: &ureq::http::Response<ureq::Body>) -> Result<()> {
    match response.status().as_u16() {
        200..=299 => Ok(()),
        401 => Err(Error::Unauthorized),
        code => Err(Error::Status(code)),
    }
}

impl Server {
    /// Finds the server behind an address typed by the user.
    pub fn connect(input: &str, device: Device) -> Result<Self> {
        let mut last = Error::Network("δεν δόθηκε διεύθυνση".into());
        for url in candidate_urls(input) {
            match Self::connect_exact(&url, device.clone()) {
                Ok(server) => return Ok(server),
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    fn connect_exact(url: &str, device: Device) -> Result<Self> {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_connect(Some(Duration::from_secs(5)))
            .timeout_global(Some(Duration::from_secs(30)))
            .http_status_as_error(false)
            // Trusts what Windows trusts, including a home certificate installed there.
            .tls_config(TlsConfig::builder().root_certs(RootCerts::PlatformVerifier).build())
            .build()
            .into();
        let response = agent.get(format!("{url}{PUBLIC_INFO}")).call()?;
        // Keep the address after any http -> https redirect, so later POSTs go straight there.
        let landed = response.get_uri().to_string();
        let url = landed.strip_suffix(PUBLIC_INFO).unwrap_or(url).to_string();
        let info: PublicInfo = read(response)?;
        Ok(Self { agent, device, url, name: info.server_name, version: info.version })
    }

    fn authorization(&self, token: Option<&str>) -> String {
        let mut value = format!(
            "MediaBrowser Client=\"kplayer\", Device=\"{}\", DeviceId=\"{}\", Version=\"{}\"",
            header_safe(&self.device.name),
            header_safe(&self.device.id),
            env!("CARGO_PKG_VERSION"),
        );
        if let Some(token) = token {
            value.push_str(&format!(", Token=\"{}\"", header_safe(token)));
        }
        value
    }

    fn get<T: DeserializeOwned>(&self, path: &str, query: &[(&str, &str)], token: Option<&str>) -> Result<T> {
        let request = self
            .agent
            .get(format!("{}{path}", self.url))
            .header("Authorization", self.authorization(token))
            .query_pairs(query.iter().copied());
        read(request.call()?)
    }

    fn post(&self, path: &str, body: &Value, token: Option<&str>) -> Result<ureq::http::Response<ureq::Body>> {
        let response = self
            .agent
            .post(format!("{}{path}", self.url))
            .header("Authorization", self.authorization(token))
            .send_json(body)?;
        check(&response)?;
        Ok(response)
    }

    pub fn quick_connect_enabled(&self) -> Result<bool> {
        self.get("/QuickConnect/Enabled", &[], None)
    }

    pub fn quick_connect_start(&self) -> Result<QuickConnect> {
        read(self.post("/QuickConnect/Initiate", &json!({}), None)?)
    }

    /// `None` until the user approves the code from another Jellyfin app.
    pub fn quick_connect_poll(&self, secret: &str) -> Result<Option<Session>> {
        let state: QuickConnect = self.get("/QuickConnect/Connect", &[("secret", secret)], None)?;
        if !state.authenticated {
            return Ok(None);
        }
        let auth = self.post("/Users/AuthenticateWithQuickConnect", &json!({ "Secret": secret }), None)?;
        read::<AuthResult>(auth).map(|a| Some(a.into()))
    }

    pub fn sign_in(&self, user: &str, password: &str) -> Result<Session> {
        let body = json!({ "Username": user, "Pw": password });
        read::<AuthResult>(self.post("/Users/AuthenticateByName", &body, None)?).map(Into::into)
    }

    pub fn with_session(self, session: Session) -> Client {
        Client { server: self, session }
    }
}

/// A signed-in connection.
#[derive(Clone)]
pub struct Client {
    server: Server,
    pub session: Session,
}

impl Client {
    pub fn server(&self) -> &Server {
        &self.server
    }

    fn get<T: DeserializeOwned>(&self, path: &str, query: &[(&str, &str)]) -> Result<T> {
        let mut all = vec![("userId", self.session.user_id.as_str())];
        all.extend_from_slice(query);
        self.server.get(path, &all, Some(&self.session.token))
    }

    fn post(&self, path: &str, body: &Value) -> Result<ureq::http::Response<ureq::Body>> {
        self.server.post(path, body, Some(&self.session.token))
    }

    fn items(&self, path: &str, query: &[(&str, &str)]) -> Result<Vec<Item>> {
        self.get::<ItemList>(path, query).map(|l| l.items)
    }

    pub fn views(&self) -> Result<Vec<Item>> {
        self.items("/UserViews", &[])
    }

    /// Up to `limit` items, without those of some libraries. An item does not say which library
    /// it is in, so these are asked the same.
    fn items_except(&self, path: &str, query: &[(&str, &str)], limit: &str, hidden: &[String]) -> Result<Vec<Item>> {
        let ask = |more: &[(&str, &str)]| self.items(path, &[query, more].concat());
        let mut found = ask(&[("limit", limit)])?;
        for library in hidden {
            if found.is_empty() {
                break;
            }
            let inside: HashSet<_> = ask(&[("limit", "1000"), ("parentId", library)])?.into_iter().map(|i| i.id).collect();
            found.retain(|i| !inside.contains(&i.id));
        }
        Ok(found)
    }

    /// `hidden`: ids of libraries that the server has. For others it would answer with everything.
    pub fn resume(&self, hidden: &[String]) -> Result<Vec<Item>> {
        self.items_except("/UserItems/Resume", &[("mediaTypes", "Video")], "20", hidden)
    }

    pub fn next_up(&self, hidden: &[String]) -> Result<Vec<Item>> {
        self.items_except("/Shows/NextUp", &[("enableResumable", "false")], "20", hidden)
    }

    /// Of series only the series itself, once: the server may answer with single episodes, and since
    /// version 12 with seasons, whose name alone does not say of what they are.
    pub fn latest(&self, view: &str) -> Result<Vec<Item>> {
        let found: Vec<Item> = self.get("/Items/Latest", &[("parentId", view), ("limit", "20")])?;
        let mut seen = HashSet::new();
        Ok(found.into_iter().map(|i| i.series().unwrap_or(i)).filter(|i| seen.insert(i.id.clone())).collect())
    }

    /// Everything in a library, or the direct contents of a folder or collection.
    pub fn children(&self, parent: &Item) -> Result<Vec<Item>> {
        let kinds = match parent.collection_type.as_deref() {
            Some("movies") => "Movie",
            Some("tvshows") => "Series",
            _ => "",
        };
        let mut query = vec![("parentId", parent.id.as_str()), ("sortBy", "SortName"), ("sortOrder", "Ascending"), ("fields", "DateCreated,Genres")];
        if !kinds.is_empty() {
            query.extend([("recursive", "true"), ("includeItemTypes", kinds)]);
        }
        self.items("/Items", &query)
    }

    pub fn search(&self, term: &str, hidden: &[String]) -> Result<Vec<Item>> {
        let query = [("searchTerm", term), ("recursive", "true"), ("includeItemTypes", "Movie,Series,Episode")];
        self.items_except("/Items", &query, "100", hidden)
    }

    pub fn item(&self, id: &str) -> Result<Item> {
        self.get(&format!("/Items/{id}"), &[])
    }

    /// All episodes of a series, in order, without ones the server does not have.
    pub fn episodes(&self, series: &str) -> Result<Vec<Item>> {
        self.items(&format!("/Shows/{series}/Episodes"), &[("isMissing", "false"), ("fields", "Overview")])
    }

    /// The episode to play after this one, if there is one.
    pub fn next_episode(&self, item: &Item) -> Result<Option<Item>> {
        let Some(series) = item.series_id.as_deref().filter(|_| item.kind == "Episode") else { return Ok(None) };
        let query = [("startItemId", item.id.as_str()), ("isMissing", "false"), ("limit", "50")];
        Ok(item.next_in(self.items(&format!("/Shows/{series}/Episodes"), &query)?))
    }

    /// One sheet of preview pictures.
    pub fn trickplay_sheet(&self, t: &Trickplay, sheet: u32) -> Result<Vec<u8>> {
        let mut response = self
            .server
            .agent
            .get(format!("{}/Videos/{}/Trickplay/{}/{sheet}.jpg", self.server.url, t.item_id, t.info.width))
            .header("Authorization", self.server.authorization(Some(&self.session.token)))
            .query("mediaSourceId", &t.media_source_id)
            .call()?;
        check(&response)?;
        Ok(response.body_mut().with_config().limit(MAX_IMAGE).read_to_vec()?)
    }

    pub fn image(&self, image: &ImageRef, width: u32) -> Result<Vec<u8>> {
        let url = format!("{}/Items/{}/Images/{}", self.server.url, image.item_id, image.kind);
        let mut response = self
            .server
            .agent
            .get(url)
            .query("maxWidth", width.to_string())
            .query("quality", "90")
            .query("tag", &image.tag)
            .call()?;
        check(&response)?;
        Ok(response.body_mut().with_config().limit(MAX_IMAGE).read_to_vec()?)
    }

    /// The text of a subtitle; `url` comes from a `Stream`.
    pub fn subtitle(&self, url: &str) -> Result<Vec<u8>> {
        let request = self.server.agent.get(url).header("Authorization", self.server.authorization(Some(&self.session.token)));
        // For one inside the video the server has to go through the whole file first.
        let mut response = request.config().timeout_global(Some(SUBTITLE_TIMEOUT)).build().call()?;
        check(&response)?;
        Ok(response.body_mut().with_config().limit(MAX_IMAGE).read_to_vec()?)
    }

    /// Header mpv must send with every request for media.
    pub fn media_header(&self) -> String {
        // mpv splits its header list on commas, so send only the token.
        format!("Authorization: MediaBrowser Token=\"{}\"", header_safe(&self.session.token))
    }

    /// Resolves an item to its original, untranscoded file.
    pub fn stream(&self, item_id: &str) -> Result<Stream> {
        let body = json!({ "UserId": self.session.user_id });
        let info: PlaybackInfo = read(self.post(&format!("/Items/{item_id}/PlaybackInfo"), &body)?)?;
        let source = info.media_sources.into_iter().next().ok_or(Error::Status(404))?;
        let base = &self.server.url;
        let subtitles = source
            .media_streams
            .iter()
            .filter(|s| s.kind == "Subtitle" && s.is_external)
            .map(|s| {
                let format = subtitle_format(s.codec.as_deref());
                Subtitle {
                    url: format!("{base}/Videos/{item_id}/{}/Subtitles/{}/Stream.{format}", source.id, s.index),
                    title: s.display_title.clone().unwrap_or_default(),
                    language: s.language.clone().unwrap_or_default(),
                }
            })
            .collect();
        let embedded_languages = source
            .media_streams
            .iter()
            .filter(|s| s.kind == "Subtitle" && !s.is_external)
            .filter_map(|s| s.language.clone())
            .collect();
        let embedded = source
            .media_streams
            .iter()
            .filter(|s| s.kind == "Subtitle" && !s.is_external)
            .map(|s| format!("{base}/Videos/{item_id}/{}/Subtitles/{}/Stream.srt", source.id, s.index))
            .collect();
        Ok(Stream {
            url: format!("{base}/Videos/{item_id}/stream?static=true&mediaSourceId={}", source.id),
            item_id: item_id.to_string(),
            media_source_id: source.id,
            play_session_id: info.play_session_id.unwrap_or_default(),
            subtitles,
            embedded_languages,
            embedded,
            duration: 0.0,
        })
    }

    pub fn report(&self, stream: &Stream, report: Report, seconds: f64, paused: bool) -> Result<()> {
        let path = match report {
            Report::Started => "/Sessions/Playing",
            Report::Progress => "/Sessions/Playing/Progress",
            Report::Stopped => "/Sessions/Playing/Stopped",
        };
        let mut body = json!({
            "ItemId": stream.item_id,
            "MediaSourceId": stream.media_source_id,
            "PlaySessionId": stream.play_session_id,
            "PositionTicks": seconds_to_ticks(seconds),
        });
        if report != Report::Stopped {
            body["CanSeek"] = json!(true);
            body["IsPaused"] = json!(paused);
            body["PlayMethod"] = json!("DirectPlay");
        }
        self.post(path, &body).map(drop)
    }

    /// Revokes this device's token on the server.
    pub fn sign_out(&self) -> Result<()> {
        self.post("/Sessions/Logout", &json!({})).map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guesses_addresses() {
        assert_eq!(
            candidate_urls(" jelly.example.com/ "),
            ["https://jelly.example.com", "http://jelly.example.com:8096", "http://jelly.example.com"]
        );
        assert_eq!(candidate_urls("10.0.0.5:8096"), ["https://10.0.0.5:8096", "http://10.0.0.5:8096"]);
        assert_eq!(candidate_urls("nas/jellyfin")[1], "http://nas:8096/jellyfin");
        assert_eq!(candidate_urls("http://nas:1234/"), ["http://nas:1234"]);
        assert!(candidate_urls("  ").is_empty());
    }

    #[test]
    fn asks_for_subtitles_the_server_can_write() {
        for (codec, format) in [("subrip", "srt"), ("ass", "ass"), ("webvtt", "webvtt"), ("PGSSUB", "PGSSUB"), ("dvd_subtitle", "dvd_subtitle"), ("microdvd", "srt"), ("sami", "srt")] {
            assert_eq!(subtitle_format(Some(codec)), format);
        }
        assert_eq!(subtitle_format(None), "srt");
    }

    #[test]
    fn header_values_cannot_break_out() {
        assert_eq!(header_safe("Υπολογιστής PC\", Token=\"x\r\n"), " PC Token=x");
    }
}
