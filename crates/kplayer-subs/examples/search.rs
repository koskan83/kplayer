//! Looks for subtitles on the real sites: `cargo run -p kplayer-subs --example search -- "Breaking Bad S01E02" [folder]`.
//! With a folder, the best one is put there. No keys are used.

use kplayer_subs::{Keys, Query, download, search};

fn main() {
    let mut args = std::env::args().skip(1);
    let query = Query::parse(&args.next().expect("a title"));
    println!("{} ({query:?})", query.label());
    let start = std::time::Instant::now();
    let answer = search(&query, &Keys::default());
    println!("{} in {:.1?}, problems: {:?}", answer.found.len(), start.elapsed(), answer.problems);
    for f in &answer.found {
        println!("{} {} {}", f.language, if f.exact { "=" } else { " " }, f.name);
    }
    if let (Some(folder), Some(best)) = (args.next(), answer.found.first()) {
        println!("{:?}", download(best, &Keys::default(), folder.as_ref()));
    }
}
