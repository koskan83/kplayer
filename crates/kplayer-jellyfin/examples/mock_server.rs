//! `cargo run --example mock_server -- <video> <poster> [port] [preview sheet]`: a fake Jellyfin for trying the UI.
//! Prints every request. Sign in with Quick Connect (approves itself) or demo/demo.

#[path = "../tests/common/mod.rs"]
mod common;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let port = args.get(2).and_then(|p| p.parse().ok()).unwrap_or(8097);
    let state = common::State {
        video: args.first().map(Into::into),
        poster: args.get(1).map(Into::into),
        sheet: args.get(3).map(Into::into),
        polls_left: 1,
        ..Default::default()
    };
    let (url, state) = common::start(port, state);
    println!("{url}");
    let (mut seen, mut reported) = (0, 0);
    loop {
        std::thread::sleep(std::time::Duration::from_millis(200));
        let s = state.lock().unwrap();
        for line in &s.log[seen..] {
            println!("{line}");
        }
        seen = s.log.len();
        for (path, body) in &s.reports[reported..] {
            println!("{path} {body}");
        }
        reported = s.reports.len();
    }
}
