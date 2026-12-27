//! From what a site sends to a text file that every player reads.

use crate::names;
use encoding_rs::{WINDOWS_1252, WINDOWS_1253};
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};

/// No subtitles are larger, neither packed nor unpacked.
pub const LIMIT: u64 = 5 << 20;
const MOST_FILES: usize = 3000;
const ENDINGS: [&str; 5] = [".srt", ".ass", ".ssa", ".vtt", ".sub"];
const BAD_ZIP: &str = "Το συμπιεσμένο αρχείο δεν ανοίγει.";

/// The subtitles as text. `episode` says which file of a pack is wanted.
pub fn text(bytes: Vec<u8>, episode: Option<(i32, i32)>, name: &str, language: &str) -> Result<String, String> {
    let bytes = if bytes.starts_with(b"PK\x03\x04") { unpack(bytes, episode, name)? } else { bytes };
    let text = decode(&bytes, language);
    if ending(&text).is_none() {
        return Err("Αυτό που ήρθε δεν είναι υπότιτλοι.".into());
    }
    Ok(text)
}

/// The names in the archive only help to choose. Nothing is ever written under them.
fn unpack(bytes: Vec<u8>, episode: Option<(i32, i32)>, name: &str) -> Result<Vec<u8>, String> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| BAD_ZIP)?;
    if zip.len() > MOST_FILES {
        return Err(BAD_ZIP.into());
    }
    let base = |path: &str| path.rsplit(['/', '\\']).next().unwrap_or("").to_string();
    let files: Vec<(usize, String)> = (0..zip.len())
        .filter_map(|i| Some((i, zip.name_for_index(i)?.ok()?.into_owned())))
        .filter(|(_, path)| !path.starts_with("__MACOSX") && ENDINGS.iter().any(|e| path.to_lowercase().ends_with(e)))
        .map(|(i, path)| (i, base(&path)))
        .collect();
    let i = choose(&files, episode, name)?;
    let mut text = Vec::new();
    // The size that the archive claims may be a lie.
    zip.by_index(i).map_err(|_| BAD_ZIP)?.take(LIMIT + 1).read_to_end(&mut text).map_err(|_| BAD_ZIP)?;
    if text.len() as u64 > LIMIT {
        return Err(TOO_LARGE.into());
    }
    Ok(text)
}

pub const TOO_LARGE: &str = "Το αρχείο είναι πολύ μεγάλο για υπότιτλους.";

fn choose(files: &[(usize, String)], episode: Option<(i32, i32)>, name: &str) -> Result<usize, String> {
    let (first, rest) = files.split_first().ok_or("Το συμπιεσμένο αρχείο δεν έχει υπότιτλους.")?;
    if rest.is_empty() {
        return Ok(first.0);
    }
    let wanted = names::Release::read(name);
    let close = |file: &str| (names::key(names::stem(file)) == names::key(names::stem(name)), wanted.likeness(&names::Release::read(file)));
    // Of equals, the first one.
    let best = |files: Vec<&(usize, String)>| files.into_iter().rev().max_by_key(|(_, f)| close(f)).map(|(i, _)| *i);
    let Some((season, number)) = episode else { return Ok(best(files.iter().collect()).unwrap_or(first.0)) };
    let says = |file: &str| {
        let q = names::parse(names::stem(file));
        q.season.zip(q.episode)
    };
    let mut right: Vec<_> = files.iter().filter(|(_, f)| says(f) == Some((season, number))).collect();
    if right.is_empty() {
        // "02 - Name.srt"
        let leading = |f: &str| f.split(|c: char| !c.is_ascii_digit()).next().and_then(|n| n.parse::<i32>().ok());
        right = files.iter().filter(|(_, f)| says(f).is_none() && leading(f) == Some(number)).collect();
    }
    best(right).ok_or("Το πακέτο δεν έχει υπότιτλους για αυτό το επεισόδιο.".into())
}

/// UTF-8 or UTF-16 when it is that, else what Windows used for the language.
fn decode(bytes: &[u8], language: &str) -> String {
    if let Some((encoding, mark)) = encoding_rs::Encoding::for_bom(bytes) {
        return encoding.decode_without_bom_handling(&bytes[mark..]).0.into_owned();
    }
    let text = String::from_utf8_lossy(bytes);
    let strange = text.chars().filter(|c| !c.is_ascii()).count();
    let broken = text.matches('\u{FFFD}').count();
    // One broken letter does not make it something else.
    if broken * 20 <= strange {
        return text.into_owned();
    }
    let encoding = if language == "el" { WINDOWS_1253 } else { WINDOWS_1252 };
    encoding.decode_without_bom_handling(bytes).0.into_owned()
}

/// What kind of subtitles it is. The names of the sites are not always right.
fn ending(text: &str) -> Option<&'static str> {
    let start = text.trim_start();
    if start.starts_with("WEBVTT") {
        Some("vtt")
    } else if start.starts_with("[Script Info]") || text.contains("\nDialogue:") {
        Some("ass")
    } else if text.contains("-->") {
        Some("srt")
    } else {
        // MicroDVD: {0}{25}Text
        let frame = |t: &str| t.strip_prefix('{').and_then(|t| t.split_once('}')).filter(|(n, _)| n.parse::<u32>().is_ok()).map(|(_, r)| r.to_string());
        frame(start).and_then(|rest| frame(&rest)).map(|_| "sub")
    }
}

/// A name that Windows and Android accept.
fn safe(name: &str) -> String {
    let clean: String = names::stem(name.trim())
        .chars()
        .map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { ' ' } else { c })
        .collect();
    let clean = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    let short: String = clean.chars().take(90).collect();
    match short.trim_matches(['.', ' ']) {
        "" => "subtitles".into(),
        // CON, NUL and COM1 are devices for Windows, whatever comes after the dot.
        s if s.split('.').next().is_some_and(is_device) => format!("_{s}"),
        s => s.into(),
    }
}

fn is_device(name: &str) -> bool {
    let name = name.trim().to_ascii_lowercase();
    let port = |p| name.strip_prefix(p).is_some_and(|n: &str| n.len() == 1 && n.as_bytes()[0].is_ascii_digit());
    matches!(name.as_str(), "con" | "prn" | "aux" | "nul") || port("com") || port("lpt")
}

/// Never over other subtitles that have the same name.
pub fn save(text: &str, name: &str, language: &str, folder: &Path) -> Result<PathBuf, String> {
    let failed = |e: std::io::Error| format!("Οι υπότιτλοι δεν αποθηκεύτηκαν: {e}");
    std::fs::create_dir_all(folder).map_err(failed)?;
    let language: String = language.chars().filter(char::is_ascii_alphanumeric).take(8).collect();
    let language = if language.is_empty() { "und".into() } else { language };
    let (name, ending) = (safe(name), ending(text).unwrap_or("srt"));
    let path = (1..)
        .map(|n| folder.join(if n == 1 { format!("{name}.{language}.{ending}") } else { format!("{name} ({n}).{language}.{ending}") }))
        .find(|path| !path.exists() || std::fs::read(path).is_ok_and(|old| old == text.as_bytes()))
        .unwrap();
    std::fs::write(&path, text).map_err(failed)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    const LINE: &str = "1\r\n00:00:01,000 --> 00:00:02,000\r\nΚαλημέρα, Ώρα!\r\n";

    fn zip(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, bytes) in files {
            zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    #[test]
    fn reads_every_encoding() {
        let utf16: Vec<u8> = "\u{FEFF}".encode_utf16().chain(LINE.encode_utf16()).flat_map(u16::to_le_bytes).collect();
        let mut nearly = LINE.repeat(5).into_bytes();
        nearly.push(0xCE);
        let greek = WINDOWS_1253.encode(LINE).0.into_owned();
        for bytes in [LINE.as_bytes().to_vec(), format!("\u{FEFF}{LINE}").into_bytes(), utf16, greek] {
            assert_eq!(decode(&bytes, "el"), LINE);
        }
        assert!(decode(&nearly, "el").starts_with(LINE));
        assert_eq!(decode(b"caf\xe9", "en"), "café");
    }

    #[test]
    fn takes_the_right_episode() {
        let sub = |n: &str| LINE.replace("Καλημέρα", n).into_bytes();
        let (one, two, ten) = (sub("ένα"), sub("δύο"), sub("δέκα"));
        let pack = zip(&[("Show.S01E10.srt", &ten), ("Show/Show.S01E01.srt", &one), ("../../Show.S01E02.srt", &two), ("read.txt", b"-->")]);
        let get = |e| text(pack.clone(), e, "Show S01", "el");
        assert!(get(Some((1, 2))).unwrap().contains("δύο"));
        assert!(get(Some((1, 10))).unwrap().contains("δέκα"));
        assert!(get(Some((2, 2))).unwrap_err().contains("επεισόδιο"));
        let bare = zip(&[("01 - A.srt", &one), ("02 - B.srt", &two)]);
        assert!(text(bare, Some((3, 2)), "x", "el").unwrap().contains("δύο"));
        let films = zip(&[("Film.DVDRip-A.srt", &one), ("Film.BluRay-B.srt", &two)]);
        assert!(text(films, None, "Film.1080p.BluRay-C", "el").unwrap().contains("δύο"));
    }

    #[test]
    fn refuses_bombs_and_other_things() {
        let bomb = zip(&[("a.srt", &vec![b' '; LIMIT as usize + 10])]);
        assert!(bomb.len() < 100_000);
        assert_eq!(text(bomb, None, "a", "el").unwrap_err(), TOO_LARGE);
        for bad in [zip(&[("a.exe", b"MZ")]), b"PK\x03\x04broken".to_vec(), b"<html>Not found</html>".to_vec(), Vec::new()] {
            assert!(text(bad, None, "a", "el").is_err());
        }
    }

    #[test]
    fn writes_safe_names() {
        for (name, good) in [
            ("The.Matrix.1999-hV.srt", "The.Matrix.1999-hV"),
            ("../../a:b?.srt", "a b"),
            ("nul", "_nul"),
            ("COM1.x", "_COM1.x"),
            ("...", "subtitles"),
        ] {
            assert_eq!(safe(name), good);
        }
        assert_eq!(safe(&"ώ".repeat(300)).chars().count(), 90);
        let folder = std::env::temp_dir().join(format!("kplayer-subs-names-{}", std::process::id()));
        let names = [LINE, LINE, "WEBVTT\n", "1\n0 --> 1\nb"].map(|t| {
            save(t, "Film", "el", &folder).unwrap().file_name().unwrap().to_string_lossy().into_owned()
        });
        std::fs::remove_dir_all(&folder).unwrap();
        assert_eq!(names, ["Film.el.srt", "Film.el.srt", "Film.el.vtt", "Film (2).el.srt"]);
    }
}
