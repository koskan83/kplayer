mod common;

use common::{State, start};
use kplayer_jellyfin::{Client, Device, Error, Report, Server};

fn device() -> Device {
    Device { id: "dev-1".into(), name: "Test PC".into() }
}

fn server(url: &str) -> Server {
    Server::connect(url, device()).unwrap()
}

fn client(url: &str) -> Client {
    let s = server(url);
    let session = s.sign_in("demo", "demo").unwrap();
    s.with_session(session)
}

#[test]
fn quick_connect_waits_for_approval() {
    let (url, _) = start(0, State { polls_left: 1, ..Default::default() });
    // Typed without "http://", as a user would.
    let s = server(url.trim_start_matches("http://"));
    assert_eq!((s.name.as_str(), s.version.as_str()), ("Mock", "12.4.0"));
    assert!(s.quick_connect_enabled().unwrap());
    let qc = s.quick_connect_start().unwrap();
    assert_eq!(qc.code, "123456");
    assert_eq!(s.quick_connect_poll(&qc.secret).unwrap(), None);
    let session = s.quick_connect_poll(&qc.secret).unwrap().unwrap();
    assert_eq!(session.user_name, "Δοκιμή");
}

#[test]
fn wrong_password_and_revoked_token_are_unauthorized() {
    let (url, _) = start(0, State::default());
    assert_eq!(server(&url).sign_in("demo", "nope").unwrap_err(), Error::Unauthorized);
    let c = client(&url);
    c.sign_out().unwrap();
    assert_eq!(c.views().unwrap_err(), Error::Unauthorized);
}

#[test]
fn unreachable_server_is_a_network_error() {
    assert!(matches!(Server::connect("http://127.0.0.1:1", device()), Err(Error::Network(_))));
}

#[test]
fn browses_library() {
    let (url, _) = start(0, State::default());
    let c = client(&url);
    let views = c.views().unwrap();
    assert_eq!(c.children(&views[0]).unwrap().len(), 60);
    assert_eq!(c.children(&views[1]).unwrap()[0].kind, "Series");
    assert_eq!(c.latest("v1").unwrap().len(), 20);
    let new = c.latest("v2").unwrap();
    assert_eq!(new.iter().map(|i| (i.id.as_str(), i.title(), i.kind.as_str())).collect::<Vec<_>>(), [("s1", "Η Σειρά", "Series")]);
    assert_eq!(new[0].image().map(|i| (i.item_id, i.tag)), Some(("s1".into(), "p".into())));
    assert_eq!(c.next_up(&[]).unwrap()[0].episode_code().as_deref(), Some("S01E02"));
    assert_eq!(c.episodes("s1").unwrap().len(), 5);
    assert_eq!(c.search("ταινία & 7", &[]).unwrap()[0].title(), "Ταινία 7");
}

#[test]
fn finds_next_episode_and_previews() {
    let sheet = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("sheet.bin");
    std::fs::write(&sheet, b"picture").unwrap();
    let (url, state) = start(0, State { sheet: Some(sheet), ..Default::default() });
    let c = client(&url);
    let next = |id: &str| c.next_episode(&c.item(id).unwrap()).unwrap().map(|e| e.id);
    assert_eq!(next("e1x3").as_deref(), Some("e2x1"));
    assert_eq!(next("e2x2"), None);
    assert_eq!(next("m3"), None);

    let previews = c.item("e1x1").unwrap().trickplay_for("src").unwrap();
    assert_eq!(c.trickplay_sheet(&previews, 1).unwrap(), b"picture");
    let last = state.lock().unwrap().log.last().cloned();
    assert_eq!(last.as_deref(), Some("GET /Videos/e1x1/Trickplay/320/1.jpg?mediaSourceId=src"));
    assert_eq!(c.item("m3").unwrap().trickplay_for("src"), None);
}

#[test]
fn plays_original_file_and_remembers_position() {
    let (url, state) = start(0, State::default());
    let c = client(&url);
    let stream = c.stream("m3").unwrap();
    assert!(stream.url.ends_with("/Videos/m3/stream?static=true&mediaSourceId=src"));
    assert_eq!(stream.preferred_subtitle(), Some(1));
    assert!(stream.subtitles[1].url.ends_with("/Videos/m3/src/Subtitles/3/Stream.srt"));

    c.report(&stream, Report::Started, 0.0, false).unwrap();
    c.report(&stream, Report::Stopped, 12.5, false).unwrap();
    assert_eq!(state.lock().unwrap().reports[1].1["PositionTicks"], 125_000_000);
    assert_eq!(c.resume(&[]).unwrap()[0].resume_position(), 12.5);
    // Without what is in a library.
    let hidden = |id: &str| [id.to_string()];
    let found = |id: &str| [c.resume(&hidden(id)), c.next_up(&hidden(id)), c.search("7", &hidden(id))].map(|l| l.unwrap().len());
    assert_eq!((found("v1"), found("v2")), ([0, 1, 0], [1, 0, 1]));
    assert_eq!(c.item("m3").unwrap().progress(), 0.625);
}
