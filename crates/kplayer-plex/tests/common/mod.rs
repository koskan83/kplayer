//! A tiny stand-in for plex.tv and a Plex Media Server in one, shared by the tests and
//! `examples/mock_plex.rs`.

use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

pub const ACCOUNT_TOKEN: &str = "account-token";
pub const SERVER_TOKEN: &str = "server-token";
pub const MACHINE: &str = "machine-1";
const MOVIES: u32 = 60;

#[derive(Default)]
pub struct State {
    pub url: String,
    pub video: Option<PathBuf>,
    pub poster: Option<PathBuf>,
    /// Polls answered "not yet" before the code counts as typed.
    pub polls_left: u32,
    pub signed_out: bool,
    /// Every request, as "METHOD /path?query".
    pub log: Vec<String>,
    /// Milliseconds, by rating key.
    pub positions: HashMap<String, i64>,
}

pub fn start(port: u16, state: State) -> (String, Arc<Mutex<State>>) {
    let listener = TcpListener::bind(("127.0.0.1", port)).unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let state = Arc::new(Mutex::new(State { url: url.clone(), ..state }));
    let shared = state.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let state = shared.clone();
            std::thread::spawn(move || drop(serve(stream, &state)));
        }
    });
    (url, state)
}

fn serve(mut stream: TcpStream, state: &Mutex<State>) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 {
            return Ok(());
        }
        let mut parts = line.split_whitespace();
        let (method, target) = (parts.next().unwrap_or("").to_string(), parts.next().unwrap_or("").to_string());
        let mut headers = HashMap::new();
        loop {
            let mut h = String::new();
            reader.read_line(&mut h)?;
            let Some((k, v)) = h.trim_end().split_once(':') else { break };
            headers.insert(k.to_ascii_lowercase(), v.trim().to_string());
        }
        let length = headers.get("content-length").and_then(|l| l.parse().ok()).unwrap_or(0);
        reader.read_exact(&mut vec![0; length])?;
        let (path, query) = target.split_once('?').unwrap_or((&target, ""));

        let mut s = state.lock().unwrap();
        s.log.push(format!("{method} {target}"));
        let token = headers.get("x-plex-token").map(String::as_str);
        let wanted = match path {
            "/identity" => None,
            p if p.starts_with("/api/v2/pins") => None,
            p if p.starts_with("/api/") => Some(ACCOUNT_TOKEN),
            _ => Some(SERVER_TOKEN),
        };
        let known = headers.contains_key("x-plex-client-identifier") || path == "/identity";
        if !known || wanted.is_some() && (token != wanted || s.signed_out) {
            let code = if known { 401 } else { 400 };
            write!(stream, "HTTP/1.1 {code} Error\r\nContent-Length: 0\r\n\r\n")?;
            continue;
        }
        let file = match path {
            "/photo/:/transcode" => Some(s.poster.clone()),
            p if p.contains("/indexes/sd/") => Some(s.poster.clone()),
            p if p.ends_with("/file.mkv") => Some(s.video.clone()),
            _ => None,
        };
        if let Some(file) = file {
            drop(s);
            match file {
                Some(f) => send_file(&mut stream, f, headers.get("range"))?,
                None => write!(stream, "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n")?,
            }
            continue;
        }
        if let Some(id) = path.strip_prefix("/library/streams/") {
            let text = if id == "3" { "Ελληνικά από Plex" } else { "English from Plex" };
            let srt = format!("1\r\n00:00:00,000 --> 00:00:19,000\r\n{text}\r\n\r\n");
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{srt}", srt.len())?;
            continue;
        }
        let reply = respond(&mut s, &method, path, query);
        drop(s);
        match reply {
            Ok(v) => {
                let text = v.to_string();
                write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{text}", text.len())?
            }
            Err(code) => write!(stream, "HTTP/1.1 {code} Error\r\nContent-Length: 0\r\n\r\n")?,
        }
    }
}

fn send_file(stream: &mut TcpStream, path: PathBuf, range: Option<&String>) -> std::io::Result<()> {
    let mut file = std::fs::File::open(path)?;
    let size = file.metadata()?.len();
    let (from, to) = range.and_then(|r| r.strip_prefix("bytes=")?.split_once('-')).unwrap_or(("0", ""));
    let from = from.parse::<u64>().unwrap_or(0).min(size);
    let end = to.parse::<u64>().map_or(size, |t| (t + 1).min(size));
    file.seek(SeekFrom::Start(from))?;
    let status = if range.is_some() { "206 Partial Content" } else { "200 OK" };
    write!(
        stream,
        "HTTP/1.1 {status}\r\nAccept-Ranges: bytes\r\nContent-Length: {}\r\nContent-Range: bytes {from}-{}/{size}\r\n\r\n",
        end - from,
        end.saturating_sub(1),
    )?;
    std::io::copy(&mut file.take(end - from), stream).map(drop)
}

fn item(s: &State, key: &str, kind: &str, title: String, extra: Value) -> Value {
    let mut v = json!({
        "librarySectionID": if kind == "movie" { 1 } else { 2 }, "ratingKey": key, "key": format!("/library/metadata/{key}"), "type": kind, "title": title, "year": 2023,
        "summary": "Μια περιγραφή από το Plex.", "duration": 20_000,
        "thumb": format!("/library/metadata/{key}/thumb/1"), "art": format!("/library/metadata/{key}/art/1"),
    });
    if let Some(at) = s.positions.get(key).filter(|p| **p > 0) {
        v["viewOffset"] = json!(at);
    }
    for (k, x) in extra.as_object().cloned().unwrap_or_default() {
        v[k] = x;
    }
    v
}

fn show(s: &State) -> Value {
    item(s, "500", "show", "Σειρά του Plex".into(), json!({ "leafCount": 5, "viewedLeafCount": 1 }))
}

/// 100 + n; its file has subtitles beside it.
fn movie(s: &State, n: u32) -> Value {
    item(s, &(100 + n).to_string(), "movie", format!("Ταινία Plex {n}"), json!({ "addedAt": 1_700_000_000 + n * 7919 % 60, "year": 1990 + n % 30 }))
}

/// 500 + 10 * season + n. Season 0 has the specials.
fn episode(s: &State, season: u32, n: u32) -> Value {
    let extra = json!({ "index": n, "parentIndex": season, "parentTitle": format!("Κύκλος {season}"),
        "grandparentRatingKey": "500", "grandparentTitle": "Σειρά του Plex", "grandparentThumb": "/library/metadata/500/thumb/1" });
    item(s, &(500 + 10 * season + n).to_string(), "episode", format!("Επεισόδιο {n}"), extra)
}

fn episodes(s: &State) -> Vec<Value> {
    [(0, 1), (1, 1), (1, 2), (1, 3), (2, 1)].map(|(a, b)| episode(s, a, b)).to_vec()
}

fn find(s: &State, key: &str) -> Option<Value> {
    let all = (1..=MOVIES).map(|n| movie(s, n)).chain([show(s)]).chain(episodes(s));
    let mut found = { all }.find(|v| v["ratingKey"] == key)?;
    if found["type"] == "show" {
        return Some(found);
    }
    let beside = json!([
        { "id": 1, "streamType": 1, "codec": "h264" },
        { "id": 2, "streamType": 3, "codec": "srt", "key": "/library/streams/2", "languageCode": "eng", "displayTitle": "English" },
        { "id": 3, "streamType": 3, "codec": "srt", "key": "/library/streams/3", "languageCode": "ell", "displayTitle": "Greek" },
    ]);
    let inside = json!([{ "id": 4, "streamType": 3, "codec": "srt", "languageCode": "eng", "index": 2 }]);
    let streams = if found["type"] == "movie" { beside } else { inside };
    found["Media"] = json!([{ "id": 1, "Part": [{ "id": 77, "key": "/library/parts/77/1/file.mkv", "container": "mkv",
        "indexes": "sd", "Stream": streams }] }]);
    Some(found)
}

fn respond(s: &mut State, method: &str, path: &str, query: &str) -> Result<Value, u16> {
    let value = |name: &str| query.split('&').find_map(|q| q.strip_prefix(name)?.strip_prefix('='));
    let some = |all: Vec<Value>| {
        let number = |name| value(name).and_then(|v| v.parse::<usize>().ok());
        let from = number("X-Plex-Container-Start").unwrap_or(0);
        // A server may send less than it was asked for.
        let size = number("X-Plex-Container-Size").unwrap_or(all.len()).min(25);
        let part: Vec<_> = all.iter().skip(from).take(size).cloned().collect();
        Ok(json!({ "MediaContainer": { "size": part.len(), "totalSize": all.len(), "Metadata": part } }))
    };
    match (method, path) {
        ("POST", "/api/v2/pins") => Ok(json!({ "id": 42, "code": "AB12", "authToken": null, "expiresIn": 900 })),
        ("GET", "/api/v2/pins/42") => {
            let ready = s.polls_left == 0;
            s.polls_left = s.polls_left.saturating_sub(1);
            Ok(json!({ "id": 42, "code": "AB12", "authToken": ready.then_some(ACCOUNT_TOKEN) }))
        }
        ("GET", "/api/v2/user") => Ok(json!({ "id": 7, "username": "demo", "title": "Δοκιμή" })),
        ("GET", "/api/v2/resources") => Ok(json!([
            { "name": "Τηλέφωνο", "provides": "client,player", "clientIdentifier": "phone", "connections": [] },
            { "name": "Κλειστός", "provides": "server", "clientIdentifier": "off", "accessToken": "x", "owned": true,
              "connections": [{ "uri": "http://127.0.0.1:1", "local": true, "relay": false }] },
            { "name": "Mock Plex", "provides": "server", "clientIdentifier": MACHINE, "accessToken": SERVER_TOKEN, "owned": true,
              "connections": [{ "uri": "http://127.0.0.1:1", "local": true, "relay": false },
                              { "uri": s.url, "local": false, "relay": false }] },
        ])),
        ("DELETE", "/api/v2/users/signout") => {
            s.signed_out = true;
            Ok(Value::Null)
        }
        ("GET", "/identity") => Ok(json!({ "MediaContainer": { "size": 0, "machineIdentifier": MACHINE } })),
        ("GET", "/library/sections") => Ok(json!({ "MediaContainer": { "Directory": [
            { "key": "1", "type": "movie", "title": "Ταινίες" }, { "key": "2", "type": "show", "title": "Σειρές" },
            { "key": "3", "type": "artist", "title": "Μουσική" },
        ]}})),
        ("GET", "/library/sections/1/all") => some((1..=MOVIES).map(|n| movie(s, n)).collect()),
        ("GET", "/library/sections/2/all") if value("type") == Some("4") => some(episodes(s)),
        ("GET", "/library/sections/2/all") => some(vec![show(s)]),
        ("GET", "/hubs/continueWatching/items") => {
            let begun = (1..=MOVIES).map(|n| movie(s, n)).chain(episodes(s)).filter(|v| !v["viewOffset"].is_null());
            some(begun.chain([episode(s, 1, 2)]).collect())
        }
        ("GET", "/hubs/search") => Ok(json!({ "MediaContainer": { "Hub": [
            { "type": "actor", "Directory": [{ "tag": "Κάποιος" }] },
            { "type": "movie", "Metadata": [movie(s, 7)] }, { "type": "show", "Metadata": [show(s)] },
        ]}})),
        ("GET", "/library/metadata/500/allLeaves") => some(episodes(s)),
        ("GET", p) if p.starts_with("/library/metadata/") => {
            some(vec![find(s, &p["/library/metadata/".len()..]).ok_or(404u16)?])
        }
        ("POST", "/:/timeline") => {
            let (key, time) = (value("ratingKey").ok_or(400u16)?, value("time").and_then(|t| t.parse().ok()).ok_or(400u16)?);
            s.positions.insert(key.into(), time);
            Ok(json!({}))
        }
        _ => Err(404),
    }
}
