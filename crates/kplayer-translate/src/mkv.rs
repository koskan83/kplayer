//! Takes a text subtitle track out of a Matroska file.

use crate::subs::{self, Cue};
use matroska_demuxer::{ContentCompAlgo, ContentEncodingValue, Frame, MatroskaFile, TrackType};
use std::fs::File;
use std::io::{BufReader, Read, Seek};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

/// For the rare line that does not say how long it lasts.
const DEFAULT_MS: u64 = 3000;

fn wrong(e: &dyn std::fmt::Display) -> String {
    format!("Δεν διαβάστηκαν οι υπότιτλοι του αρχείου: {e}")
}

/// `nth` counts the subtitle tracks from zero. Reads through the whole file, so it can take a while.
pub fn read(path: &Path, nth: usize, stop: &AtomicBool) -> Result<Vec<Cue>, String> {
    let file = File::open(path).map_err(|e| wrong(&e))?;
    read_from(BufReader::with_capacity(1 << 20, file), nth, stop)
}

/// The same for a file that is somewhere else.
pub fn read_from(file: impl Read + Seek, nth: usize, stop: &AtomicBool) -> Result<Vec<Cue>, String> {
    let mut mkv = MatroskaFile::open(file).map_err(|e| wrong(&e))?;
    let track = mkv.tracks().iter().filter(|t| t.track_type() == TrackType::Subtitle).nth(nth);
    let track = track.ok_or_else(|| wrong(&"δεν βρέθηκαν"))?;
    let id = track.track_number().get();
    let ass = track.codec_id().contains("ASS") || track.codec_id().contains("SSA");
    let packing = match track.content_encodings().and_then(|e| e.first()).map(|e| e.encoding()) {
        Some(ContentEncodingValue::Compression(c)) => Some((c.algo(), c.settings().unwrap_or_default().to_vec())),
        Some(_) => return Err(wrong(&"είναι κλειδωμένοι")),
        None => None,
    };
    let scale = mkv.info().timestamp_scale().get();
    let ms = |t: u64| t.saturating_mul(scale) / 1_000_000;

    let (mut cues, mut frame) = (Vec::new(), Frame::default());
    while mkv.next_frame(&mut frame).map_err(|e| wrong(&e))? {
        if stop.load(Ordering::Relaxed) {
            return Err(String::new());
        }
        if frame.track != id {
            continue;
        }
        let data = match &packing {
            None => frame.data.clone(),
            Some((ContentCompAlgo::Stripping, front)) => [front, frame.data.as_slice()].concat(),
            Some((ContentCompAlgo::Zlib, _)) => {
                let mut out = Vec::new();
                let limit = flate2::read::ZlibDecoder::new(frame.data.as_slice()).take(1 << 20);
                { limit }.read_to_end(&mut out).map_err(|e| wrong(&e))?;
                out
            }
            Some(_) => return Err(wrong(&"άγνωστη συμπίεση")),
        };
        let text = String::from_utf8_lossy(&data);
        let text = if ass { subs::ass_text(&text) } else { Some(&*text) };
        let start = ms(frame.timestamp);
        let end = start + frame.duration.map_or(DEFAULT_MS, ms);
        cues.extend(text.and_then(|t| subs::cue(start, end, t)));
    }
    Ok(subs::tidy(cues))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn element(id: &[u8], content: &[u8]) -> Vec<u8> {
        let size = (content.len() as u32 | 0x1000_0000).to_be_bytes();
        [id, &size, content].concat()
    }

    /// A small file with a video and two subtitle tracks.
    fn sample() -> Vec<u8> {
        let track = |number: u8, kind: u8, codec: &str| {
            let parts = [
                element(&[0xd7], &[number]),
                element(&[0x73, 0xc5], &[number]),
                element(&[0x83], &[kind]),
                element(&[0x86], codec.as_bytes()),
                if kind == 1 { element(&[0xe0], &[element(&[0xb0], &[16]), element(&[0xba], &[16])].concat()) } else { vec![] },
            ];
            element(&[0xae], &parts.concat())
        };
        let block = |track: u8, at: i16, text: &str| {
            let head = [vec![0x80 | track], at.to_be_bytes().to_vec(), vec![0]].concat();
            let parts = [element(&[0xa1], &[head, text.as_bytes().to_vec()].concat()), element(&[0x9b], &[0x03, 0xe8])];
            element(&[0xa0], &parts.concat())
        };
        let head = [element(&[0x42, 0x82], b"matroska"), element(&[0x42, 0x87], &[4]), element(&[0x42, 0x85], &[2])];
        let info = [element(&[0x4d, 0x80], b"t"), element(&[0x57, 0x41], b"t")];
        let tracks = [track(1, 1, "V_TEST"), track(2, 17, "S_TEXT/UTF8"), track(3, 17, "S_TEXT/ASS")];
        let cluster = [
            element(&[0xe7], &[0x07, 0xd0]),
            block(1, 0, "picture"),
            block(2, 0, "First"),
            block(3, 500, "0,0,Default,,0,0,0,,{\\i1}Second, really"),
        ];
        let segment = [
            element(&[0x15, 0x49, 0xa9, 0x66], &info.concat()),
            element(&[0x16, 0x54, 0xae, 0x6b], &tracks.concat()),
            element(&[0x1f, 0x43, 0xb6, 0x75], &cluster.concat()),
        ];
        [element(&[0x1a, 0x45, 0xdf, 0xa3], &head.concat()), element(&[0x18, 0x53, 0x80, 0x67], &segment.concat())].concat()
    }

    #[test]
    fn takes_out_the_right_track() {
        let path = std::env::temp_dir().join(format!("kplayer-mkv-test-{}.mkv", std::process::id()));
        std::fs::write(&path, sample()).unwrap();
        let read = |nth| read(&path, nth, &AtomicBool::new(false));
        let (first, second, none) = (read(0), read(1), read(2));
        std::fs::remove_file(&path).unwrap();
        let cue = |start, text: &str, italic| Cue { start, end: start + 1000, text: text.into(), italic, top: false };
        assert_eq!(first.unwrap(), [cue(2000, "First", false)]);
        assert_eq!(second.unwrap(), [cue(2500, "Second, really", true)]);
        assert!(none.is_err());
    }
}
