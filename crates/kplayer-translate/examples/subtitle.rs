//! Translates a subtitle file with the local model and prints the result:
//! `cargo run --release --example subtitle -- <model folder> <subtitle file>`

use kplayer_translate::{Engine, Local, subs};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cues = subs::parse(&subs::decode(&std::fs::read(&args[1]).unwrap()));
    let start = std::time::Instant::now();
    let mut local = Local::load(args[0].as_ref()).unwrap();
    eprintln!("loaded in {:?}", start.elapsed());
    let start = std::time::Instant::now();
    let mut found = std::collections::HashMap::new();
    for wanted in (0..cues.len()).collect::<Vec<_>>().chunks(local.together(false)) {
        found.extend(local.translate(&cues, wanted).unwrap());
    }
    eprintln!("{} cues in {:?}", cues.len(), start.elapsed());
    print!("{}", subs::write(&cues, |i| found.get(&i).cloned()));
}
