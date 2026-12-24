//! Downloads the local model: `cargo run --release --example fetch_model -- <folder>`

use kplayer_translate::model;

fn main() {
    let dir = std::env::args().nth(1).expect("folder");
    let result = model::download(model::ADDRESS, dir.as_ref(), &false.into(), |percent| {
        if percent % 10 == 0 {
            println!("{percent}%");
        }
    });
    println!("{result:?}, ready: {}", model::is_ready(dir.as_ref()));
}
