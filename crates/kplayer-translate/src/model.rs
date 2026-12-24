//! The files of the local model: OPUS-MT English to Greek, by the Language Technology group of the
//! University of Helsinki, under CC-BY 4.0.

use std::path::Path;
use std::sync::atomic::AtomicBool;

/// One exact version, so that the checksums hold.
pub const ADDRESS: &str =
    "https://huggingface.co/Helsinki-NLP/opus-mt-tc-big-en-el/resolve/bb9aa4d8929451dd2396f399f7aa184c788d565b";

/// Name, bytes and SHA-256; the big one last.
type FileInfo = (&'static str, u64, &'static str);
const FILES: [FileInfo; 3] = [
    ("source.spm", 798_543, "88b64b8dedc045a78ff259f0910ec8970b042f2210ed2575e9a37ea440fb8307"),
    ("vocab.json", 2_378_080, "9471bb9e28087dbc7961228a7a7495d3f6dd3e5a6c62cfc89d9efd2fc243340e"),
    ("model.safetensors", 473_343_730, "a698fc2dbaf3bcfc3d3155c3e24e141c7171a746688610f71265af1945d7f731"),
];

fn complete(dir: &Path, (name, size, _): &FileInfo) -> bool {
    std::fs::metadata(dir.join(name)).is_ok_and(|m| m.len() == *size)
}

pub fn is_ready(dir: &Path) -> bool {
    FILES.iter().all(|f| complete(dir, f))
}

/// Fetches what is missing. `progress` gets a percentage.
pub fn download(address: &str, dir: &Path, stop: &AtomicBool, progress: impl FnMut(u32)) -> Result<(), String> {
    fetch(address, dir, &FILES, stop, progress)
}

fn fetch(address: &str, dir: &Path, files: &[FileInfo], stop: &AtomicBool, mut progress: impl FnMut(u32)) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let agent = kplayer_fetch::agent(None);
    let total: u64 = files.iter().map(|f| f.1).sum();
    let (mut before, mut shown) = (0, 0);
    for file in files {
        let (name, size, sum) = *file;
        if !complete(dir, file) {
            kplayer_fetch::file(&agent, &format!("{address}/{name}"), &dir.join(name), size, sum, stop, |bytes| {
                let percent = ((before + bytes) * 100 / total) as u32;
                if percent != shown {
                    shown = percent;
                    progress(percent);
                }
            })
            .map_err(|e| format!("{name}: {e}"))?;
        }
        before += size;
    }
    Ok(())
}
