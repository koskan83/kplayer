mod common;

use common::{State, start};
use kplayer_jellyfin::{Device, Error, Report};
use kplayer_plex::{Account, Client};
use std::io::{Read, Seek, SeekFrom};

fn account(url: &str) -> Account {
    Account::new(url, Device { id: "dev-1".into(), name: "Υπολογιστής PC".into() })
}

fn client(url: &str) -> Client {
    let account = account(url);
    let session = account.pin_poll(&account.pin_start().unwrap()).unwrap().unwrap();
    account.servers(&session).unwrap().clients.remove(0)
}

fn id(key: &str) -> String {
    format!("plex:{}:{key}", common::MACHINE)
}

#[test]
fn signs_in_with_a_code_and_finds_servers() {
    let (url, _) = start(0, State { polls_left: 1, ..Default::default() });
    let account = account(&url);
    let pin = account.pin_start().unwrap();
    assert_eq!(pin.code, "AB12");
    assert_eq!(account.pin_poll(&pin).unwrap(), None);
    let session = account.pin_poll(&pin).unwrap().unwrap();
    assert_eq!((session.user_id.as_str(), session.user_name.as_str()), ("7", "Δοκιμή"));
    let found = account.servers(&session).unwrap();
    assert_eq!(found.clients.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Mock Plex"]);
    assert_eq!(found.silent, ["Κλειστός"]);
    account.sign_out(&session).unwrap();
    assert_eq!(account.servers(&session).err(), Some(Error::Unauthorized));
    assert_eq!(found.clients[0].views().err(), Some(Error::Unauthorized));
}

#[test]
fn browses_library() {
    let (url, _) = start(0, State::default());
    let c = client(&url);
    let views = c.views().unwrap();
    assert_eq!(views.iter().map(|v| v.title()).collect::<Vec<_>>(), ["Ταινίες", "Σειρές"]);
    // Arrives in three parts.
    let movies = c.children(&views[0]).unwrap();
    assert_eq!((movies.len(), movies[59].title()), (60, "Ταινία Plex 60"));
    assert_eq!(c.latest(&views[0]).unwrap().len(), 20);
    let series = c.latest(&views[1]).unwrap();
    assert_eq!((series.len(), series[0].kind.as_str(), series[0].id.clone()), (1, "Series", id("500")));
    assert_eq!(c.search("ταινία & 7", &[]).unwrap().iter().map(|i| i.kind.as_str()).collect::<Vec<_>>(), ["Movie", "Series"]);
    assert_eq!(c.item("m3").unwrap_err(), Error::Status(404));
    assert!(c.owns(&id("101")) && !c.owns("101") && !c.owns("plex:other:101"));
}

#[test]
fn finds_next_episode() {
    let (url, _) = start(0, State::default());
    let c = client(&url);
    let next = |key: &str| c.next_episode(&c.item(&id(key)).unwrap()).unwrap().map(|e| e.id);
    assert_eq!(c.episodes(&id("500")).unwrap().last().unwrap().id, id("501"));
    assert_eq!(next("513"), Some(id("521")));
    assert_eq!((next("521"), next("501"), next("103")), (None, None, None));
}

#[test]
fn plays_original_file_and_remembers_position() {
    let (url, state) = start(0, State::default());
    let c = client(&url);
    let stream = c.stream(&id("103")).unwrap();
    assert_eq!(stream.url, format!("{url}/library/parts/77/1/file.mkv"));
    assert_eq!((stream.preferred_subtitle(), stream.duration), (Some(1), 20.0));
    assert!(String::from_utf8(c.subtitle(&stream.subtitles[1].url).unwrap()).unwrap().contains("Ελληνικά"));
    // The token stays with its server.
    assert!(c.subtitle("http://127.0.0.1:1/library/streams/3").is_err() && c.open("http://127.0.0.1:1/x").is_err());
    let inside = c.stream(&id("511")).unwrap();
    assert_eq!((inside.subtitles.len(), inside.embedded_languages), (0, vec!["eng".to_string()]));

    c.report(&stream, Report::Started, 0.0, false).unwrap();
    c.report(&stream, Report::Progress, 5.0, true).unwrap();
    c.report(&stream, Report::Stopped, 12.5, false).unwrap();
    let last = state.lock().unwrap().log.last().cloned().unwrap();
    assert!(last.starts_with("POST /:/timeline?ratingKey=103&") && last.ends_with("&state=stopped&time=12500&duration=20000"));
    assert_eq!(c.resume(&[]).unwrap().iter().map(|i| i.resume_position()).collect::<Vec<_>>(), [12.5]);
    assert_eq!(c.next_up(&[]).unwrap()[0].id, id("512"));
    // Without what is in a library.
    let views = c.views().unwrap();
    let found = |n: usize| {
        let hidden = [views[n].id.clone()];
        [c.resume(&hidden), c.next_up(&hidden), c.search("7", &hidden)].map(|l| l.unwrap().len())
    };
    assert_eq!((found(0), found(1)), ([0, 1, 1], [1, 0, 1]));
}

#[test]
fn fetches_pictures() {
    let poster = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("poster.bin");
    std::fs::write(&poster, b"picture").unwrap();
    let (url, state) = start(0, State { poster: Some(poster), ..Default::default() });
    let c = client(&url);
    let movie = c.item(&id("103")).unwrap();
    assert_eq!(c.image(&movie.image().unwrap(), 320).unwrap(), b"picture");
    assert_eq!(c.previews(&id("103"), "5").unwrap(), None);
    let previews = c.previews(&id("103"), "77").unwrap().unwrap();
    let frame = previews.frame(11.0).unwrap();
    assert_eq!(c.preview(&previews, frame.sheet).unwrap(), b"picture");
    assert_eq!(state.lock().unwrap().log.last().unwrap(), "GET /library/parts/77/indexes/sd/10000");
}

#[test]
fn reads_a_remote_file_in_parts() {
    let video = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("video.bin");
    let bytes: Vec<u8> = (0..1_500_000u32).map(|n| (n % 251) as u8).collect();
    std::fs::write(&video, &bytes).unwrap();
    let (url, state) = start(0, State { video: Some(video), ..Default::default() });
    let c = client(&url);
    let mut file = c.open(&c.stream(&id("511")).unwrap().url).unwrap();
    let requests = || state.lock().unwrap().log.iter().filter(|l| l.contains("file.mkv")).count();
    let mut all = Vec::new();
    file.read_to_end(&mut all).unwrap();
    assert!(all == bytes);
    assert_eq!(requests(), 3);
    let mut some = [0; 10];
    file.seek(SeekFrom::Start(1000)).unwrap();
    file.read_exact(&mut some).unwrap();
    assert_eq!(some, bytes[1000..1010]);
    // Small steps back stay in memory.
    file.seek(SeekFrom::Current(-10)).unwrap();
    file.read_exact(&mut some).unwrap();
    assert_eq!((some.as_slice(), requests()), (&bytes[1000..1010], 4));
}
