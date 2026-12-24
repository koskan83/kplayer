//! `cargo run --example mock_plex -- <video.mkv> <poster> [port]`: a fake plex.tv with one server, for
//! trying the UI. Prints every request. A debug build of kplayer finds it through KPLAYER_PLEX_URL.

#[path = "../tests/common/mod.rs"]
mod common;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let port = args.get(2).and_then(|p| p.parse().ok()).unwrap_or(8098);
    let state =
        common::State { video: args.first().map(Into::into), poster: args.get(1).map(Into::into), polls_left: 2, ..Default::default() };
    let (url, state) = common::start(port, state);
    println!("{url}");
    let mut seen = 0;
    loop {
        std::thread::sleep(std::time::Duration::from_millis(200));
        let s = state.lock().unwrap();
        for line in &s.log[seen..] {
            println!("{line}");
        }
        seen = s.log.len();
    }
}
