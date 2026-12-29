//! The requests that the Android app makes, against the stand-in servers of the other crates.

#[path = "../../kplayer-jellyfin/tests/common/mod.rs"]
mod jellyfin;
#[path = "../../kplayer-plex/tests/common/mod.rs"]
mod plex;

use kplayer_android::App;
use serde_json::{Value, json};
use std::time::{Duration, Instant};

fn app(name: &str) -> App {
    App::new("dev-1", "Κινητό", std::env::temp_dir().join(format!("kplayer-android-{name}-{}", std::process::id())))
}

fn ask(app: &App, request: Value) -> Value {
    let mut answer: Value = serde_json::from_str(&app.call(&request.to_string())).unwrap();
    assert!(answer["error"].is_null(), "{request}: {answer}");
    answer["ok"].take()
}

fn signed_in(name: &str) -> (App, std::sync::Arc<std::sync::Mutex<jellyfin::State>>) {
    let (url, state) = jellyfin::start(0, jellyfin::State::default());
    let app = app(name);
    assert_eq!(ask(&app, json!({ "op": "jellyfin_connect", "address": url }))["quick"], true);
    ask(&app, json!({ "op": "jellyfin_login", "user": "demo", "password": "demo" }));
    (app, state)
}

#[test]
fn signs_in_and_comes_back() {
    let (url, _) = jellyfin::start(0, jellyfin::State { polls_left: 1, ..Default::default() });
    let first = app("in");
    let early: Value = serde_json::from_str(&first.call(r#"{"op":"jellyfin_login"}"#)).unwrap();
    assert!(early["error"].is_string());
    ask(&first, json!({ "op": "jellyfin_connect", "address": url }));
    let wrong: Value = serde_json::from_str(&first.call(r#"{"op":"jellyfin_login","user":"x","password":"y"}"#)).unwrap();
    assert_eq!(wrong["error"], "Λάθος όνομα ή κωδικός.");
    assert_eq!(ask(&first, json!({ "op": "jellyfin_quick_start" })), "123456");
    assert_eq!(ask(&first, json!({ "op": "jellyfin_quick_poll" })), Value::Null);
    let session = ask(&first, json!({ "op": "jellyfin_quick_poll" }));
    assert_eq!((&session["url"], &session["user_name"]), (&json!(url), &json!("Δοκιμή")));
    // The next time the app starts.
    let second = app("in");
    let back = ask(&second, json!({ "op": "restore", "jellyfin": session, "plex": null }));
    assert_eq!(back, json!({ "problems": [], "empty": false }));
    assert!(!ask(&second, json!({ "op": "page", "place": "home" }))["sections"].as_array().unwrap().is_empty());
    assert_eq!(ask(&second, json!({ "op": "jellyfin_sign_out" })), true);
    assert_eq!(ask(&app("in"), json!({ "op": "restore" }))["empty"], true);
}

#[test]
fn a_revoked_sign_in_is_told_apart() {
    let (app, state) = signed_in("revoked");
    state.lock().unwrap().signed_out = true;
    let answer: Value = serde_json::from_str(&app.call(r#"{"op":"page","place":"home"}"#)).unwrap();
    assert_eq!(answer["signed_out"], true);
}

#[test]
fn walks_from_home_to_an_episode_and_reports() {
    let (app, state) = signed_in("walk");
    let home = ask(&app, json!({ "op": "page", "place": "home" }));
    assert_eq!(home["views"].as_array().unwrap().len(), 2);
    assert_eq!(home["top"]["more"], "s1");
    let new = |page: &Value| page["sections"].as_array().unwrap().iter().any(|s| s["title"] == "Νέα: Ταινίες");
    let without = ask(&app, json!({ "op": "page", "place": "home", "hidden": ["v1"] }));
    // It is still named, so that it can be brought back.
    assert_eq!((new(&home), new(&without), without["views"].as_array().unwrap().len()), (true, false, 2));
    let next = |page: &Value| page.to_string().contains("e1x2");
    // Neither its episodes nor its films are found anywhere else.
    assert!(next(&home) && !next(&ask(&app, json!({ "op": "page", "place": "home", "hidden": ["v2"] }))));
    let search = |hidden: Value| ask(&app, json!({ "op": "page", "place": "search", "term": "7", "hidden": hidden }))["sections"].as_array().unwrap().len();
    // One that this server does not have changes nothing.
    assert_eq!((search(json!([])), search(json!(["v1"])), search(json!(["gone"]))), (1, 0, 1));
    let folder = ask(&app, json!({ "op": "page", "place": "item", "id": "v1" }));
    assert_eq!((folder["sections"][0]["items"].as_array().unwrap().len(), &folder["sections"][0]["grid"]), (60, &json!(true)));
    let series = ask(&app, json!({ "op": "page", "place": "item", "id": "s1" }));
    assert_eq!(series["sections"].as_array().unwrap().len(), 2);
    assert_eq!(series["top"]["play"]["item"]["id"], "e1x1");
    let stream = ask(&app, json!({ "op": "stream", "id": "e1x3" }));
    assert_eq!(stream["title"], "Η Σειρά S01E03 · Επεισόδιο 3");
    assert_eq!(stream["subtitles"][1]["select"], true);
    assert!(stream["headers"].as_str().unwrap().contains(jellyfin::TOKEN));
    for what in ["started", "progress", "stopped"] {
        ask(&app, json!({ "op": "report", "id": "e1x3", "what": what, "position": 5.0, "paused": false }));
    }
    // About something that is no longer on.
    ask(&app, json!({ "op": "report", "id": "e1x1", "what": "stopped", "position": 9.0 }));
    let paths: Vec<_> = state.lock().unwrap().reports.iter().map(|(p, _)| p.clone()).collect();
    assert_eq!(paths, ["/Sessions/Playing", "/Sessions/Playing/Progress", "/Sessions/Playing/Stopped"]);
    assert_eq!(ask(&app, json!({ "op": "stream", "id": "e1x3" }))["position"], 5.0);
    assert_eq!(ask(&app, json!({ "op": "next", "id": "e1x3" }))["id"], "e2x1");
    assert_eq!(ask(&app, json!({ "op": "next", "id": "e2x2" })), Value::Null);
}

#[test]
fn plex_is_there_after_the_code() {
    let (url, _) = plex::start(0, plex::State { polls_left: 1, ..Default::default() });
    let app = app("plex");
    app.use_plex(&url);
    assert_eq!(ask(&app, json!({ "op": "plex_pin" })), "AB12");
    assert_eq!(ask(&app, json!({ "op": "plex_poll" })), Value::Null);
    let answer = ask(&app, json!({ "op": "plex_poll" }));
    assert_eq!(answer["session"]["user_name"], "Δοκιμή");
    assert!(answer["problem"].as_str().unwrap().contains("Κλειστός"));
    let home = ask(&app, json!({ "op": "page", "place": "home" }));
    let id = home["sections"].as_array().unwrap().iter().flat_map(|s| s["items"].as_array().unwrap()).find(|i| i["playable"] == true).unwrap()["id"].clone();
    assert!(ask(&app, json!({ "op": "stream", "id": id }))["headers"].as_str().unwrap().contains("X-Plex-Token"));
    ask(&app, json!({ "op": "plex_sign_out" }));
    assert_eq!(ask(&app, json!({ "op": "page", "place": "home" }))["views"], json!([]));
}

/// Answers every request like Gemini, once.
fn gemini() -> String {
    use std::io::{Read, Write};
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", server.local_addr().unwrap());
    std::thread::spawn(move || {
        for mut stream in server.incoming().flatten() {
            let (mut request, mut buffer) = (Vec::new(), [0; 4096]);
            while !String::from_utf8_lossy(&request).contains("responseJsonSchema") {
                let n = stream.read(&mut buffer).unwrap();
                request.extend_from_slice(&buffer[..n]);
            }
            let text = json!([{ "i": 0, "t": "Αγγλικά από τον server" }]).to_string();
            let body = json!({ "candidates": [{ "content": { "parts": [{ "text": text }] } }] }).to_string();
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
        }
    });
    address
}

#[test]
fn translates_a_subtitle_of_the_server() {
    let (app, _) = signed_in("translate");
    let stream = ask(&app, json!({ "op": "stream", "id": "e2x1" }));
    let file = &stream["subtitles"][0]["url"];
    ask(&app, json!({ "op": "translate", "id": "e2x1", "file": file, "model": "small", "key": "k", "address": gemini() }));
    let end = Instant::now() + Duration::from_secs(20);
    let ready = loop {
        let news = ask(&app, json!({ "op": "translate_poll", "position": 0.0 }));
        assert!(news["error"].is_null() && Instant::now() < end, "{news}");
        if news["reload"] == true {
            break news;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let path = std::path::PathBuf::from(ready["file"].as_str().unwrap());
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::remove_dir_all(path.parent().unwrap().parent().unwrap()).unwrap();
    assert!(text.contains("Αγγλικά από τον server"), "{text}");
    ask(&app, json!({ "op": "translate_stop" }));
    assert_eq!(ask(&app, json!({ "op": "translate_poll" })), Value::Null);
    // Inside a file that is not an mkv there is nothing to read.
    let no: Value = serde_json::from_str(&app.call(r#"{"op":"translate","path":"/sdcard/a.mp4"}"#)).unwrap();
    assert!(no["error"].as_str().unwrap().contains("mkv"));
}

/// One server for the sites with subtitles and for a list of channels. Tells which addresses were asked.
fn web() -> (String, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
    use std::io::{BufRead, BufReader, Write};
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", server.local_addr().unwrap());
    let log = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let (base, seen) = (address.clone(), log.clone());
    std::thread::spawn(move || {
        for mut stream in server.incoming().flatten() {
            let mut request = String::new();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            while reader.read_line(&mut request).is_ok_and(|n| n > 2) {}
            let path = request.split_whitespace().nth(1).unwrap_or("").to_string();
            let body = if path.starts_with("/catalog/series") {
                json!({ "metas": [{ "id": "tt7", "name": "Η Σειρά", "releaseInfo": "2001-" }] }).to_string()
            } else if path.starts_with("/catalog/movie") {
                json!({ "metas": [{ "id": "tt8", "name": "The Matrix", "releaseInfo": "1999" }] }).to_string()
            } else if path.starts_with("/subtitles/") {
                json!({ "subtitles": [{ "id": "1", "url": format!("{base}/a.srt"), "lang": "ell", "subtitleFileName": "Matrix.srt" }] }).to_string()
            } else if path == "/releases" {
                let sum = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
                json!([{ "assets": [{
                    "name": "kplayer-0.9.0.apk", "size": 3, "digest": format!("sha256:{sum}"), "browser_download_url": format!("{base}/app"),
                }] }]).to_string()
            } else if path == "/app" {
                "abc".into()
            } else if path == "/a.srt" {
                "1\n00:00:01,000 --> 00:00:02,000\nΓεια\n".into()
            } else {
                "#EXTM3U\n#EXTINF:-1 tvg-id=\"ERT1.gr\",ERT 1 (1080p) [Geo-blocked]\nhttps://e/1.m3u8|User-Agent=Box\n".into()
            };
            seen.lock().unwrap().push(path);
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
        }
    });
    (address, log)
}

#[test]
fn finds_subtitles_on_other_sites() {
    let (app, _) = signed_in("subs");
    let (url, log) = web();
    app.use_subtitle_sites(kplayer_subs::Sites { titles: url.clone(), open: url, ..Default::default() });
    let search = |name: &str, id: Value, typed: bool| {
        ask(&app, json!({ "op": "subs_search", "name": name, "id": id, "typed": typed, "opensubtitles": "", "subdl": "" }))
    };
    assert_eq!(search("Επεισόδιο 3", json!("e1x3"), false)["title"], "Η Σειρά S01E03");
    assert_eq!(log.lock().unwrap().last().unwrap(), "/subtitles/series/tt7:1:3.json");
    // What the user types counts more than what is on.
    let answer = search("the matrix 1999", json!("e1x3"), true);
    assert_eq!(answer, json!({
        "title": "the matrix (1999)", "problems": [],
        "found": [{ "provider": "OpenSubtitles", "id": "open-1", "name": "Matrix", "language": "el", "exact": false }],
    }));
    assert_eq!(search("The.Matrix.1999.mkv", Value::Null, false)["title"], "The Matrix (1999)");
    let got = ask(&app, json!({ "op": "subs_download", "id": "open-1", "provider": "OpenSubtitles", "opensubtitles": "", "subdl": "" }));
    assert_eq!((&got["language"], &got["name"]), (&json!("el"), &json!("Matrix")));
    let path = std::path::PathBuf::from(got["file"].as_str().unwrap());
    assert!(path.ends_with("subtitles/Matrix.el.srt") && std::fs::read_to_string(&path).unwrap().contains("Γεια"));
    std::fs::remove_dir_all(path.parent().unwrap().parent().unwrap()).unwrap();
    let old: Value = serde_json::from_str(&app.call(r#"{"op":"subs_download","id":"x","provider":"SubDL"}"#)).unwrap();
    assert_eq!(old["error"], "Ψάξε ξανά για υπότιτλους.");
}

#[test]
fn lists_television() {
    let app = app("tv");
    let (url, _) = web();
    app.use_tv_lists(vec![kplayer_tv::BuiltIn { name: "Ελλάδα".into(), url: format!("{url}/gr.m3u") }]);
    let answer = ask(&app, json!({ "op": "tv_channels", "lists": ["/no/such.m3u"], "refresh": false }));
    std::fs::remove_dir_all(std::env::temp_dir().join(format!("kplayer-android-tv-{}", std::process::id()))).unwrap();
    assert_eq!(answer, json!({
        "channels": [{
            "id": "ert1", "name": "ΕΡΤ1", "group": "Εθνικά", "logo": "", "url": "https://e/1.m3u8", "user_agent": "Box",
            "referrer": "", "quality": "1080p", "geo_blocked": true, "part_time": false,
        }],
        "problems": ["Λίστα «such.m3u»: το αρχείο δεν ανοίγει."],
    }));
}

#[test]
fn brings_a_newer_version() {
    let app = app("update");
    let (url, _) = web();
    app.use_releases(&format!("{url}/releases"));
    let look = |version: &str| ask(&app, json!({ "op": "update_look", "version": version }));
    assert_eq!(look("0.8.0"), json!({ "version": "0.9.0", "size": 3 }));
    let file = std::path::PathBuf::from(ask(&app, json!({ "op": "update_fetch" })).as_str().unwrap());
    assert!(file.ends_with("updates/kplayer-0.9.0.apk") && std::fs::read_to_string(&file).unwrap() == "abc");
    assert_eq!(ask(&app, json!({ "op": "update_progress" })), 1.0);
    // Once it is installed, the file is not needed.
    assert_eq!(look("0.9.0"), Value::Null);
    assert!(!file.exists());
    std::fs::remove_dir_all(file.parent().unwrap().parent().unwrap()).unwrap();
}
