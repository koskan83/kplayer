//! The search against stand-ins for all sites. The answers have the form that the real ones give.

use kplayer_subs::{Found, Keys, Query, Sites, download_at, search_at};
use serde_json::json;
use std::io::{BufRead, BufReader, Cursor, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

const GREEK: &str = "1\n00:00:01,000 --> 00:00:02,000\nΚαλημέρα\n";
const KEY: &str = "secret-key-123";

type Log = Arc<Mutex<Vec<String>>>;

/// Serves every site at once, and keeps "METHOD /path?query key body" of each request.
fn start() -> (Sites, Log) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let log = Log::default();
    let (shared, base) = (log.clone(), url.clone());
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (log, base) = (shared.clone(), base.clone());
            std::thread::spawn(move || serve(stream, &base, &log));
        }
    });
    let sites = Sites {
        titles: url.clone(),
        open: format!("{url}/open"),
        opensubtitles: format!("{url}/com"),
        subdl: format!("{url}/subdl"),
        subdl_files: format!("{url}/files"),
    };
    (sites, log)
}

fn serve(mut stream: TcpStream, base: &str, log: &Log) -> Option<()> {
    let mut reader = BufReader::new(stream.try_clone().ok()?);
    let mut line = String::new();
    reader.read_line(&mut line).ok()?;
    let (mut length, mut key) = (0, String::new());
    loop {
        let mut header = String::new();
        reader.read_line(&mut header).ok()?;
        let Some((name, value)) = header.trim().split_once(':') else { break };
        match name.to_ascii_lowercase().as_str() {
            "content-length" => length = value.trim().parse().ok()?,
            "api-key" => key = value.trim().into(),
            _ => {}
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).ok()?;
    let target = line.rsplit_once(' ')?.0.to_string();
    log.lock().unwrap().push(format!("{target} {key} {}", String::from_utf8_lossy(&body)));
    let (status, answer) = answer(&target, &key, base);
    write!(stream, "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", answer.len()).ok()?;
    stream.write_all(&answer).ok()
}

fn answer(target: &str, key: &str, base: &str) -> (u16, Vec<u8>) {
    let ok = |v: serde_json::Value| (200, v.to_string().into_bytes());
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    match path {
        "GET /catalog/series/top/search=Breaking%20Bad.json" => ok(json!({ "metas": [
            { "id": "tt2387761", "name": "Breaking Bad: Original Minisodes", "releaseInfo": "2009" },
            { "id": "tt0903747", "name": "Breaking Bad", "releaseInfo": "2008–2013" },
        ] })),
        "GET /catalog/movie/top/search=Wonder%20Woman.json" => ok(json!({ "metas": [
            { "id": "tt0451279", "name": "Wonder Woman", "releaseInfo": "2017" },
            { "id": "tt7126948", "name": "Wonder Woman 1984", "releaseInfo": "2020" },
        ] })),
        _ if path.starts_with("GET /catalog") => ok(json!({ "metas": [] })),
        "GET /open/subtitles/movie/tt7126948.json" => ok(json!({ "subtitles": [{ "id": "9", "url": "x", "lang": "ell", "subtitleFileName": "ww.srt" }] })),
        "GET /open/subtitles/series/tt0903747:1:2.json" => {
            let sub = |id: &str, lang: &str, file: &str, release: &str, group: Option<&str>, fps: u32| {
                json!({ "id": id, "url": format!("{base}/good.srt"), "lang": lang, "subtitleFileName": file, "movieReleaseName": release, "releaseGroup": group, "fpsMilli": fps })
            };
            ok(json!({ "subtitles": [
                sub("1", "eng", "Breaking.Bad.S01E02.720p.BluRay.X264-REWARD.srt", "Breaking.Bad.S01.720p.BluRay.X264-REWARD", Some("REWARD"), 23976),
                sub("2", "slv", "a.srt", "a", None, 0),
                sub("3", "ell", "bb102.srt", "Breaking Bad", None, 25000),
                sub("4", "ell", "bb102.srt", "Breaking Bad", None, 25000),
                sub("5", "ell", "bb102.srt", "Breaking Bad", None, 23976),
                sub("6", "ell", "bb 1x02.srt", "Breaking.Bad.S01.720p.BluRay.X264-REWARD", Some("REWARD"), 23976),
                sub("7", "ell", "Breaking.Bad.S01E03.720p.BluRay.X264-REWARD.srt", "", None, 23976),
            ] }))
        }
        "GET /com/subtitles" if key != KEY => (403, b"{\"message\":\"You cannot consume this service\"}".to_vec()),
        "GET /com/subtitles" => ok(json!({ "total_count": 2, "data": [
            { "id": "77", "type": "subtitle", "attributes": { "language": "el", "fps": 23.976, "release": "Breaking.Bad.S01E02.HDTV-X", "files": [{ "file_id": 4242, "cd_number": 1, "file_name": "Breaking.Bad.S01E02.HDTV-X" }] } },
            { "id": "78", "type": "subtitle", "attributes": { "language": "el", "release": null, "files": [] } },
        ] })),
        "POST /com/download" => ok(json!({ "link": format!("{base}/good.srt"), "file_name": "x.srt", "remaining": 99 })),
        "GET /subdl/subtitles" if !query.contains(KEY) => (403, b"{\"status\":false,\"error\":\"not_authorized\"}".to_vec()),
        "GET /subdl/subtitles" if query.contains("film_name") => ok(json!({ "status": false, "error": "can't find movie or tv" })),
        "GET /subdl/subtitles" => ok(json!({ "status": true, "results": [], "subtitles": [
            { "release_name": "Breaking.Bad.S01.WEB-DL-PACK", "name": "SUBDL.zip::1.zip", "lang": "greek", "language": "EL", "url": format!("/subtitle/1-2.zip?api_key={KEY}"), "season": 1, "episode": null, "full_season": true },
            { "release_name": "Breaking.Bad.S01E05", "name": "b.zip", "language": "EL", "url": "/subtitle/3.zip", "episode_from": 5, "episode_end": 5 },
        ] })),
        "GET /files/subtitle/1-2.zip" if query.contains(KEY) => {
            let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
            for (name, text) in [("S01E01.srt", "Λάθος"), ("S01E02.srt", "Σωστό")] {
                zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
                zip.write_all(GREEK.replace("Καλημέρα", text).as_bytes()).unwrap();
            }
            (200, zip.finish().unwrap().into_inner())
        }
        "GET /good.srt" => (200, GREEK.into()),
        "GET /large.srt" => (200, vec![b'a'; 6 << 20]),
        _ => (404, b"no".to_vec()),
    }
}

fn folder(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("kplayer-subs-{name}-{}", std::process::id()))
}

fn video() -> Query {
    Query::parse("Breaking.Bad.S01E02.720p.BluRay.x264-REWARD.mkv")
}

#[test]
fn best_first_and_everything_once() {
    let (sites, _) = start();
    let answer = search_at(&sites, &video(), &Keys::default());
    let found: Vec<_> = answer.found.iter().map(|f| (f.id.as_str(), f.language.as_str(), f.name.as_str(), f.exact)).collect();
    assert_eq!(found, [
        ("open-6", "el", "Breaking.Bad.S01.720p.BluRay.X264-REWARD", true),
        ("open-3", "el", "bb102", false),
        ("open-5", "el", "bb102 · 23.976 fps", false),
        ("open-1", "en", "Breaking.Bad.S01E02.720p.BluRay.X264-REWARD", true),
    ]);
    assert_eq!(answer.problems, [""; 0]);
}

#[test]
fn asks_the_sites_of_the_user_and_hides_the_keys() {
    let (sites, log) = start();
    let keys = Keys { opensubtitles: format!(" {KEY}\n"), subdl: KEY.into() };
    assert!(!format!("{keys:?}").contains(KEY));
    let answer = search_at(&sites, &video(), &keys);
    assert!(answer.problems.is_empty() && !format!("{answer:?}").contains(KEY), "{answer:?}");
    let by = |provider: &str| -> Vec<&Found> { answer.found.iter().filter(|f| f.provider == provider).collect() };
    let (com, subdl) = (by("OpenSubtitles.com"), by("SubDL"));
    assert_eq!((com.len(), subdl.len(), subdl[0].name.as_str()), (1, 1, "Breaking.Bad.S01.WEB-DL-PACK"));
    let log_now = log.lock().unwrap().join("\n");
    assert!(log_now.contains("ai_translated=exclude&episode_number=2&foreign_parts_only=exclude&languages=el,en&parent_imdb_id=903747&season_number=1")
        || log_now.contains("languages=el%2Cen&parent_imdb_id=903747&season_number=1"), "{log_now}");

    let folder = folder("keys");
    let text = |found| std::fs::read_to_string(download_at(&sites, found, &keys, &folder).unwrap()).unwrap();
    assert_eq!(text(com[0]), GREEK);
    assert!(log.lock().unwrap().iter().any(|l| l.contains("POST /com/download") && l.contains("{\"file_id\":4242}") && l.contains(KEY)));
    assert!(text(subdl[0]).contains("Σωστό"));
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn one_that_fails_does_not_spoil_the_others() {
    let (mut sites, _) = start();
    let wrong = Keys { opensubtitles: "wrong-1".into(), subdl: "wrong-2".into() };
    let answer = search_at(&sites, &video(), &wrong);
    assert_eq!(answer.found.len(), 4);
    assert_eq!(answer.problems, ["OpenSubtitles.com: το κλειδί δεν έγινε δεκτό.", "SubDL: το κλειδί δεν έγινε δεκτό."]);
    // Nobody is there.
    sites.titles = "http://127.0.0.1:1".into();
    sites.opensubtitles = "http://127.0.0.1:1".into();
    let answer = search_at(&sites, &Query { imdb: Some("tt0903747".into()), ..video() }, &Keys { opensubtitles: KEY.into(), ..Default::default() });
    assert_eq!((answer.found.len(), answer.problems.len()), (4, 1));
    assert!(!answer.problems[0].contains(KEY) && !answer.problems[0].contains("127.0.0.1"), "{answer:?}");
}

#[test]
fn unknown_titles_and_missing_episodes_are_told() {
    let (sites, _) = start();
    let problems = |name: &str, key: &str| search_at(&sites, &Query::parse(name), &Keys { subdl: key.into(), ..Default::default() }).problems;
    assert_eq!(problems("Ανύπαρκτο", KEY), ["OpenSubtitles: δεν βρέθηκε ο τίτλος «Ανύπαρκτο»."]);
    assert!(problems("Breaking Bad S01", "")[0].contains("επεισόδιο"));
    assert_eq!(problems("  ", "").len(), 1);
    // The year is part of the title.
    let answer = search_at(&sites, &Query::parse("Wonder Woman 1984"), &Keys::default());
    assert_eq!((answer.found.len(), answer.problems.len()), (1, 0));
}

#[test]
fn keeps_only_subtitles() {
    let (sites, _) = start();
    let folder = folder("files");
    let get = |path: &str, name: &str| {
        let found = Found {
            provider: "OpenSubtitles".into(),
            id: "1".into(),
            name: name.into(),
            language: "el".into(),
            exact: false,
            address: format!("{}/{path}", sites.titles),
        };
        download_at(&sites, &found, &Keys::default(), &folder)
    };
    assert_eq!(get("good.srt", "../../Film: 1.srt").unwrap(), folder.join("Film 1.el.srt"));
    assert!(get("large.srt", "a").unwrap_err().contains("μεγάλο"));
    assert_eq!(get("gone.srt", "a").unwrap_err(), "OpenSubtitles: απάντησε 404.");
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1);
    std::fs::remove_dir_all(folder).unwrap();
}
