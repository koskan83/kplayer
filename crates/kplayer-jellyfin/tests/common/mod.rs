//! A tiny stand-in for a Jellyfin 12 server, shared by the tests and `examples/mock_server.rs`.

use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

pub const TOKEN: &str = "test-token";

#[derive(Default)]
pub struct State {
    pub video: Option<PathBuf>,
    pub poster: Option<PathBuf>,
    /// A sheet of preview pictures, 5 by 2.
    pub sheet: Option<PathBuf>,
    /// Quick Connect polls answered "not yet" before approval.
    pub polls_left: u32,
    pub signed_out: bool,
    /// (path, body) of every playback report.
    pub reports: Vec<(String, Value)>,
    /// Paths requested, for checking what a client asked for.
    pub log: Vec<String>,
    pub positions: HashMap<String, i64>,
}

pub fn start(port: u16, state: State) -> (String, Arc<Mutex<State>>) {
    let listener = TcpListener::bind(("127.0.0.1", port)).unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let state = Arc::new(Mutex::new(state));
    let shared = state.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let state = shared.clone();
            std::thread::spawn(move || {
                let _ = serve(stream, &state);
            });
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
        let method = parts.next().unwrap_or("").to_string();
        let target = parts.next().unwrap_or("").to_string();
        let mut headers = HashMap::new();
        loop {
            let mut h = String::new();
            reader.read_line(&mut h)?;
            let Some((k, v)) = h.trim_end().split_once(':') else { break };
            headers.insert(k.to_ascii_lowercase(), v.trim().to_string());
        }
        let length = headers.get("content-length").and_then(|l| l.parse().ok()).unwrap_or(0);
        let mut body = vec![0; length];
        reader.read_exact(&mut body)?;
        let body = serde_json::from_slice(&body).unwrap_or(Value::Null);
        let (path, query) = target.split_once('?').unwrap_or((&target, ""));

        let mut s = state.lock().unwrap();
        s.log.push(format!("{method} {target}"));
        let authorized = !s.signed_out
            && headers.get("authorization").is_some_and(|a| a.contains(&format!("Token=\"{TOKEN}\"")));
        let public = path.starts_with("/System/Info/Public")
            || path.starts_with("/QuickConnect")
            || path.starts_with("/Users/Authenticate")
            || path.contains("/Images/");
        if !public && !authorized {
            write!(stream, "HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\n\r\n")?;
            continue;
        }
        if path.ends_with("/stream") || path.contains("/Images/") || path.contains("/Trickplay/") {
            let file = if path.ends_with("/stream") {
                s.video.clone()
            } else if path.contains("/Images/") {
                s.poster.clone()
            } else {
                s.sheet.clone()
            };
            drop(s);
            match file {
                Some(f) => send_file(&mut stream, f, headers.get("range"))?,
                None => write!(stream, "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n")?,
            }
            continue;
        }
        if path.contains("/Subtitles/") {
            // "Ελληνικά" / "English" as plain UTF-8 .srt files.
            let text = if path.contains("/Subtitles/3/") { "Ελληνικά από server" } else { "English from server" };
            let srt = format!("1\r\n00:00:00,000 --> 00:00:19,000\r\n{text}\r\n\r\n");
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{srt}", srt.len())?;
            continue;
        }
        let reply = respond(&mut s, &method, path, query, body);
        drop(s);
        match reply {
            Ok(v) if v.is_null() => write!(stream, "HTTP/1.1 204 No Content\r\n\r\n")?,
            Ok(v) => {
                let text = v.to_string();
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{text}",
                    text.len()
                )?
            }
            Err(code) => write!(stream, "HTTP/1.1 {code} Error\r\nContent-Length: 0\r\n\r\n")?,
        }
    }
}

fn send_file(stream: &mut TcpStream, path: PathBuf, range: Option<&String>) -> std::io::Result<()> {
    let mut file = std::fs::File::open(path)?;
    let size = file.metadata()?.len();
    let start = range
        .and_then(|r| r.strip_prefix("bytes=")?.split('-').next()?.parse::<u64>().ok())
        .unwrap_or(0)
        .min(size);
    file.seek(SeekFrom::Start(start))?;
    let status = if range.is_some() { "206 Partial Content" } else { "200 OK" };
    write!(
        stream,
        "HTTP/1.1 {status}\r\nAccept-Ranges: bytes\r\nContent-Length: {}\r\nContent-Range: bytes {start}-{}/{size}\r\n\r\n",
        size - start,
        size.saturating_sub(1),
    )?;
    std::io::copy(&mut file, stream).map(drop)
}

fn item(s: &State, id: &str, name: &str, kind: &str, extra: Value) -> Value {
    let mut v = json!({
        "Id": id, "Name": name, "Type": kind, "ImageTags": { "Primary": format!("tag-{id}") },
        "BackdropImageTags": [format!("back-{id}")],
        "ProductionYear": 2024, "RunTimeTicks": 200_000_000i64,
        "Overview": "Μια σύντομη περιγραφή, για να φαίνεται πώς μοιάζει το κείμενο στη σελίδα.",
        "UserData": { "PlaybackPositionTicks": s.positions.get(id).copied().unwrap_or(0), "Played": false },
    });
    for (k, x) in extra.as_object().cloned().unwrap_or_default() {
        v[k] = x;
    }
    v
}

fn movie(s: &State, n: u32) -> Value {
    let name = match n {
        9 => "Μια ταινία με έναν ιδιαίτερα μεγάλο τίτλο που δεν χωράει πουθενά ολόκληρος".into(),
        _ => format!("Ταινία {n}"),
    };
    let genres = if n % 2 == 0 { json!(["Κωμωδία"]) } else { json!(["Δράμα", "Μυστηρίου"]) };
    let mut v = item(
        s,
        &format!("m{n}"),
        &name,
        "Movie",
        json!({ "ProductionYear": 1990 + n * 7 % 35, "CommunityRating": f64::from(n * 13 % 50) / 10.0 + 5.0, "Genres": genres,
                "DateCreated": format!("2026-{:02}-{:02}T10:00:00.0000000Z", n * 5 % 12 + 1, n % 28 + 1) }),
    );
    v["UserData"]["Played"] = json!(n % 3 == 0);
    // Some have no poster.
    if n % 11 == 4 {
        v["ImageTags"] = json!({});
    }
    v
}

fn episode(s: &State, season: u32, n: u32) -> Value {
    item(
        s,
        &format!("e{season}x{n}"),
        &format!("Επεισόδιο {n}"),
        "Episode",
        json!({ "SeriesId": "s1", "SeriesName": "Η Σειρά", "SeasonName": format!("Κύκλος {season}"),
                "ParentIndexNumber": season, "IndexNumber": n }),
    )
}

fn respond(s: &mut State, method: &str, path: &str, query: &str, body: Value) -> Result<Value, u16> {
    let has = |part: &str| query.split('&').any(|q| q == part);
    let list = |items: Vec<Value>| Ok(json!({ "TotalRecordCount": items.len(), "StartIndex": 0, "Items": items }));
    let auth = json!({ "AccessToken": TOKEN, "User": { "Id": "u1", "Name": "Δοκιμή" } });
    match (method, path) {
        ("GET", "/System/Info/Public") => Ok(json!({ "ServerName": "Mock", "Version": "12.4.0" })),
        ("GET", "/QuickConnect/Enabled") => Ok(json!(true)),
        ("POST", "/QuickConnect/Initiate") => Ok(json!({ "Secret": "sec", "Code": "123456", "Authenticated": false })),
        ("GET", "/QuickConnect/Connect") if has("secret=sec") => {
            let approved = s.polls_left == 0;
            s.polls_left = s.polls_left.saturating_sub(1);
            Ok(json!({ "Secret": "sec", "Code": "123456", "Authenticated": approved }))
        }
        ("POST", "/Users/AuthenticateWithQuickConnect") if body["Secret"] == "sec" => Ok(auth),
        ("POST", "/Users/AuthenticateByName") if body["Username"] == "demo" && body["Pw"] == "demo" => Ok(auth),
        ("POST", "/Users/AuthenticateByName") => Err(401),
        ("GET", _) if !has("userId=u1") => Err(400),
        ("GET", "/UserViews") => list(vec![
            item(s, "v1", "Ταινίες", "CollectionFolder", json!({ "CollectionType": "movies" })),
            item(s, "v2", "Σειρές", "CollectionFolder", json!({ "CollectionType": "tvshows" })),
            item(s, "v3", "Βιβλία", "CollectionFolder", json!({ "CollectionType": "books" })),
        ]),
        ("GET", "/UserItems/Resume") => {
            let started: Vec<_> = (1..=60)
                .filter(|_| !query.contains("parentId=") || has("parentId=v1"))
                .filter(|n| s.positions.get(&format!("m{n}")).is_some_and(|p| *p > 0))
                .map(|n| movie(s, n))
                .collect();
            list(started)
        }
        ("GET", "/Shows/NextUp") if has("parentId=v1") => list(vec![]),
        ("GET", "/Shows/NextUp") => list(vec![episode(s, 1, 2)]),
        ("GET", "/Items/Latest") if has("parentId=v1") => Ok((1..=20).map(|n| movie(s, n)).collect()),
        // Version 12 sends a season when all that is new belongs to it.
        ("GET", "/Items/Latest") => Ok(json!([
            item(s, "season2", "Κύκλος 2", "Season", json!({ "SeriesId": "s1", "SeriesName": "Η Σειρά", "SeriesPrimaryImageTag": "p" })),
            item(s, "season1", "Κύκλος 1", "Season", json!({ "SeriesId": "s1", "SeriesName": "Η Σειρά" })),
            episode(s, 1, 3),
        ])),
        ("GET", "/Items") if query.contains("searchTerm=") && has("parentId=v2") => list(vec![]),
        ("GET", "/Items") if query.contains("searchTerm=") => list(vec![movie(s, 7)]),
        ("GET", "/Items") if has("parentId=v1") && has("includeItemTypes=Movie") => {
            list((1..=60).map(|n| movie(s, n)).collect())
        }
        ("GET", "/Items") if has("parentId=v2") => list(vec![item(s, "s1", "Η Σειρά", "Series", json!({}))]),
        ("GET", "/Shows/s1/Episodes") => {
            let mut all = [(1, 1), (1, 2), (1, 3), (2, 1), (2, 2)].map(|(a, b)| episode(s, a, b)).to_vec();
            if let Some(from) = query.split('&').find_map(|q| q.strip_prefix("startItemId=")) {
                all = all.into_iter().skip_while(|e| e["Id"] != from).collect();
            }
            list(all)
        }
        ("GET", "/Items/s1") => Ok(item(s, "s1", "Η Σειρά", "Series", json!({}))),
        ("GET", p) if p.starts_with("/Items/e") => {
            let (a, b) = p["/Items/e".len()..].split_once('x').ok_or(404u16)?;
            let mut e = episode(s, a.parse().map_err(|_| 404u16)?, b.parse().map_err(|_| 404u16)?);
            e["Trickplay"] = json!({ "src": { "320": { "Width": 320, "Height": 180, "TileWidth": 5, "TileHeight": 2,
                "ThumbnailCount": 20, "Interval": 1000, "Bandwidth": 1 } } });
            Ok(e)
        }
        ("GET", p) if p.starts_with("/Items/m") => {
            Ok(movie(s, p["/Items/m".len()..].parse().map_err(|_| 404u16)?))
        }
        // The second season has no Greek subtitles.
        ("POST", p) if p.starts_with("/Items/e2") && p.ends_with("/PlaybackInfo") => Ok(json!({
            "PlaySessionId": "ps", "MediaSources": [{ "Id": "src", "MediaStreams": [
                { "Type": "Subtitle", "Index": 2, "Codec": "subrip", "Language": "eng", "IsExternal": true, "DisplayTitle": "English" },
            ]}],
        })),
        ("POST", p) if p.ends_with("/PlaybackInfo") => Ok(json!({
            "PlaySessionId": "ps", "MediaSources": [{ "Id": "src", "MediaStreams": [
                { "Type": "Video", "Index": 0 }, { "Type": "Audio", "Index": 1, "Language": "eng" },
                { "Type": "Subtitle", "Index": 2, "Codec": "subrip", "Language": "eng", "IsExternal": true, "DisplayTitle": "English" },
                { "Type": "Subtitle", "Index": 3, "Codec": "subrip", "Language": "gre", "IsExternal": true, "DisplayTitle": "Greek" },
            ]}],
        })),
        ("POST", p) if p.starts_with("/Sessions/Playing") => {
            if let (Some(id), Some(ticks)) = (body["ItemId"].as_str(), body["PositionTicks"].as_i64()) {
                s.positions.insert(id.to_string(), ticks);
            }
            s.reports.push((p.to_string(), body));
            Ok(Value::Null)
        }
        ("POST", "/Sessions/Logout") => {
            s.signed_out = true;
            Ok(Value::Null)
        }
        _ => Err(404),
    }
}
