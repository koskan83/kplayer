//! The lists and the streams against a stand-in server.

use kplayer_tv::{Answer, BuiltIn, Channel, answers, channels_from};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

const FIRST: &str = "#EXTM3U\n\
    #EXTINF:-1 tvg-id=\"Corfu.gr\" tvg-logo=\"\" group-title=\"News\",Corfu TV (720p)\nhttps://a/corfu\n\
    #EXTINF:-1 tvg-id=\"SkaiTV.gr@SD\" group-title=\"General\",Skai TV (720p) [Not 24/7]\nhttp://a/skai\n\
    #EXTINF:-1 tvg-id=\"ANT1.gr@SD\" group-title=\"Entertainment\",ANT1 (1080p)\nhttp://m/ant1\n\
    #EXTINF:-1 tvg-id=\"Disney.uk@SD\" group-title=\"Kids\",Disney\nhttps://a/disney\n";
const SECOND: &str = "#EXTM3U\r\n\
    #EXTINF:-1 tvg-id=\"ERT1.gr\" tvg-logo=\"https://l/1.png\" group-title=\"Greece\",ERT 1 Ⓖ\r\nhttps://e/1.mpd\r\n\
    #EXTINF:-1 tvg-id=\"Corfu.gr\" tvg-logo=\"https://l/c.png\" group-title=\"Greece\",Corfu\r\nhttps://b/corfu\r\n\
    #EXTINF:-1 tvg-id=\"SkaiTV.gr\" group-title=\"Greece\",Skai\r\nhttps://b/skai\r\n\
    #EXTINF:-1 tvg-id=\"ANT1.gr\" group-title=\"Greece\",ANT1 Ⓖ\r\nhttps://m/ant1\r\n\
    #EXTINF:-1 tvg-id=\"Mad.gr\" group-title=\"Greece\",Mad Ⓨ\r\nhttps://www.youtube.com/c/x/live\r\n";
const OWN: &str = "#EXTM3U\n#EXTINF:-1 group-title=\"Δικά μου\",ERT 1\nhttp://own/1|User-Agent=Box\n#EXTINF:-1,Β\nhttp://own/2\n\
    #EXTINF:-1,Β\nhttp://own/3\n#EXTINF:-1,Κακό\nfile:///etc/passwd\n";

/// Counts the requests, and is "offline" while `down`.
fn start() -> (String, Arc<AtomicU32>, Arc<AtomicU32>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (count, down) = (Arc::new(AtomicU32::new(0)), Arc::new(AtomicU32::new(0)));
    let (seen, off) = (count.clone(), down.clone());
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut request = String::new();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            while reader.read_line(&mut request).is_ok_and(|n| n > 2) {}
            seen.fetch_add(1, Ordering::SeqCst);
            let path = request.split_whitespace().nth(1).unwrap_or("").split('?').next().unwrap().to_string();
            let (status, kind, body) = match path.as_str() {
                _ if off.load(Ordering::SeqCst) == 1 => (503, "", ""),
                "/first.m3u" => (200, "", FIRST),
                "/second.m3u" => (200, "", SECOND),
                "/own.m3u" => (200, "", OWN),
                "/live.m3u8" => (200, "", "#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXTINF:4,\n1.ts\n"),
                // Only for the player that it knows.
                "/picky" if request.contains("Box") && request.contains("http://site/") => (200, "video/mp2t", "video"),
                "/page" => (200, "text/html", "<html></html>"),
                _ => (404, "text/html", "no"),
            };
            let _ = write!(stream, "HTTP/1.1 {status} X\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
    });
    (url, count, down)
}

fn folder(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("kplayer-tv-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    folder
}

fn built_in(url: &str) -> Vec<BuiltIn> {
    ["first", "second"].map(|n| BuiltIn { name: n.into(), url: format!("{url}/{n}.m3u") }).into()
}

fn row(c: &Channel) -> (&str, &str, &str, &str) {
    (&c.group, &c.id, &c.name, &c.url)
}

#[test]
fn makes_one_list_of_all() {
    let (url, ..) = start();
    let folder = folder("merge");
    let file = folder.join("δική μου.m3u");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(&file, OWN).unwrap();
    let own = [file.to_str().unwrap().to_string(), format!("{url}/live.m3u8"), format!("{url}/gone.m3u?password=1234"), " ".into()];
    let Answer { channels, problems } = channels_from(&built_in(&url), &own, &folder.join("cache"), false);
    std::fs::remove_dir_all(&folder).unwrap();
    let live = format!("{url}/live.m3u8");
    let host = url.trim_start_matches("http://");
    let mut expected = vec![
        ("Εθνικά", "ert1", "ΕΡΤ1", "https://e/1.mpd"),
        ("Εθνικά", "ant1", "ANT1", "https://m/ant1"),
        ("Εθνικά", "skai", "ΣΚΑΪ", "https://b/skai"),
        ("Περιφερειακά", "corfu", "Corfu TV", "https://a/corfu"),
        ("Δικά μου", "own-ert 1", "ERT 1", "http://own/1"),
    ];
    let own_live = format!("own-{host}");
    expected.push(("Οι λίστες μου", &own_live, host, &live));
    expected.push(("Οι λίστες μου", "own-β", "Β", "http://own/2"));
    expected.push(("Οι λίστες μου", "own-β-2", "Β", "http://own/3"));
    assert_eq!(channels.iter().map(row).collect::<Vec<_>>(), expected);
    // What only the other list knows.
    assert!(channels[0].geo_blocked && channels[1].geo_blocked && !channels[2].geo_blocked);
    assert_eq!((channels[3].logo.as_str(), channels[4].user_agent.as_str()), ("https://l/c.png", "Box"));
    assert_eq!(problems, [format!("Λίστα «{host}»: απάντησε 404.")]);
}

#[test]
fn keeps_a_copy_for_when_there_is_no_internet() {
    let (url, count, down) = start();
    let cache = folder("cache");
    let get = |refresh| channels_from(&built_in(&url), &[], &cache, refresh);
    let first = get(false);
    assert_eq!((first.channels.len(), count.load(Ordering::SeqCst)), (4, 2));
    assert_eq!(get(false), first);
    assert_eq!(count.load(Ordering::SeqCst), 2, "asked again on the same day");
    down.store(1, Ordering::SeqCst);
    let refreshed = get(true);
    assert_eq!((refreshed.channels, refreshed.problems.len()), (first.channels.clone(), 2));
    // Two days later, still without internet.
    for copy in std::fs::read_dir(&cache).unwrap() {
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(2 * 24 * 60 * 60);
        std::fs::File::options().write(true).open(copy.unwrap().path()).unwrap().set_modified(old).unwrap();
    }
    assert_eq!(get(false), first);
    std::fs::remove_dir_all(&cache).unwrap();
    let nothing = get(false);
    assert_eq!((nothing.channels.len(), nothing.problems.len()), (0, 2));
}

#[test]
fn knows_which_streams_answer() {
    let (url, ..) = start();
    let channel = |path: &str| Channel { url: format!("{url}{path}"), ..Default::default() };
    assert!(answers(&channel("/live.m3u8")));
    assert!(!answers(&channel("/page")) && !answers(&channel("/gone")) && !answers(&channel("/picky")));
    assert!(answers(&Channel { user_agent: "Box".into(), referrer: "http://site/".into(), ..channel("/picky") }));
    assert!(answers(&Channel { url: url.replace("http", "rtmp"), ..Default::default() }));
    assert!(!answers(&Channel { url: "rtmp://127.0.0.1:1/x".into(), ..Default::default() }));
}
