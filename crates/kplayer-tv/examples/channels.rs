//! Prints all channels: `cargo run -p kplayer-tv --example channels -- [--check] [--refresh] [own lists…]`.
//! `--check` also asks every stream whether it answers.

use kplayer_tv::{Channel, answers, channels};
use std::collections::BTreeMap;

fn main() {
    let (options, lists): (Vec<_>, Vec<_>) = std::env::args().skip(1).partition(|a| a.starts_with("--"));
    let has = |option: &str| options.iter().any(|o| o == option);
    let answer = channels(&lists, &std::env::temp_dir().join("kplayer-tv-example"), has("--refresh"));
    let works = |c: &Channel| if has("--check") { Some(answers(c)) } else { None };
    let checked: Vec<_> = std::thread::scope(|s| {
        // A few at a time, or the line is the one that is tested.
        let parts: Vec<_> = answer.channels.chunks(answer.channels.len().div_ceil(16).max(1)).collect();
        let started: Vec<_> = parts.into_iter().map(|part| s.spawn(move || part.iter().map(works).collect::<Vec<_>>())).collect();
        started.into_iter().flat_map(|t| t.join().unwrap()).collect()
    });
    let mut counts = BTreeMap::<&str, (u32, u32)>::new();
    let mut group = "";
    for (c, works) in answer.channels.iter().zip(&checked) {
        if group != c.group {
            group = &c.group;
            println!("\n{group}");
        }
        let count = counts.entry(group).or_default();
        *count = (count.0 + 1, count.1 + u32::from(*works == Some(true)));
        let state = works.map_or(" ", |w| if w { "+" } else { "-" });
        let marks = [(c.geo_blocked, "μόνο στη χώρα του"), (c.part_time, "όχι όλη μέρα")].iter().filter(|m| m.0).map(|m| m.1).collect::<Vec<_>>();
        println!("{state} {} [{}] {} {} {}", c.name, c.id, c.quality, marks.join(", "), c.url);
    }
    let sum = |f: fn(&(u32, u32)) -> u32| counts.values().map(f).sum::<u32>();
    println!("\n{} channels, problems: {:?}", sum(|c| c.0), answer.problems);
    if has("--check") {
        println!("{} answer; by group (all, answer): {counts:?}", sum(|c| c.1));
    }
}
