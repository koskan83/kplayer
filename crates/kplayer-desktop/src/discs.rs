//! DVD and Blu-ray as they are kept on a computer: an image (`.iso`) or the folder of the disc.
//! mpv is told which kind it is, so what is there is looked at first.

use std::io::Read;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Dvd,
    BluRay,
    /// An image with ordinary files in it.
    Files,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Disc {
    kind: Kind,
    /// The image, or the folder that has the folder of the video in it.
    root: PathBuf,
}

/// The folder that has the video, on each kind.
const FOLDERS: [(&str, Kind); 2] = [("VIDEO_TS", Kind::Dvd), ("BDMV", Kind::BluRay)];
/// The names of the folders are near the start of an image.
const LOOK_IN: u64 = 4 << 20;

fn kind_of_folder(path: &Path) -> Option<Kind> {
    let name = path.file_name()?.to_str()?;
    FOLDERS.iter().find(|(folder, _)| folder.eq_ignore_ascii_case(name)).map(|(_, kind)| *kind)
}

/// Whether this is the folder of a disc by its name alone, so that nothing is asked of the network.
pub fn is_folder(path: &Path) -> bool {
    kind_of_folder(path).is_some()
}

/// The folder of a disc has the same name on all of them: the one around it says which film it is.
pub fn title(path: &Path) -> Option<String> {
    let kind = kind_of_folder(path)?;
    let film = path.parent().and_then(Path::file_name).map(|n| n.to_string_lossy().into_owned());
    Some(film.unwrap_or_else(|| if kind == Kind::Dvd { "DVD" } else { "Blu-ray" }.into()))
}

fn has_extension(path: &Path, extensions: &[&str]) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| extensions.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

fn place(bytes: &[u8], text: &str) -> Option<usize> {
    // UDF and Joliet may have two bytes for each letter.
    let wide: Vec<u8> = text.bytes().flat_map(|b| [0, b]).collect();
    let find = |what: &[u8]| bytes.windows(what.len()).position(|w| w == what);
    [find(text.as_bytes()), find(&wide)].into_iter().flatten().min()
}

fn kind_of_image(path: &Path) -> Option<Kind> {
    let mut start = Vec::new();
    std::fs::File::open(path).ok()?.take(LOOK_IN).read_to_end(&mut start).ok()?;
    // Where the volume of a disc begins. Without it this is a video with the wrong name.
    let volume = start.get(0x8000..0x10000)?;
    if !["CD001", "NSR02", "NSR03"].iter().any(|mark| volume.windows(5).any(|w| w == mark.as_bytes())) {
        return None;
    }
    let found = FOLDERS.iter().filter_map(|(folder, kind)| Some((place(&start, folder)?, *kind)));
    Some(found.min_by_key(|(at, _)| *at).map_or(Kind::Files, |(_, kind)| kind))
}

/// What to play for a path, when it is a disc: an image, its folder, the folder around that, or one of
/// the files that lead to the video.
pub fn at(path: &Path) -> Option<Disc> {
    if path.is_dir() {
        if let Some(kind) = kind_of_folder(path) {
            return Some(Disc { kind, root: path.parent()?.into() });
        }
        let kind = FOLDERS.iter().find(|(folder, _)| path.join(folder).is_dir())?.1;
        return Some(Disc { kind, root: path.into() });
    }
    if has_extension(path, &["ifo", "bdmv"]) {
        return at(path.parent().filter(|p| is_folder(p))?);
    }
    let kind = has_extension(path, &["iso", "img", "udf"]).then(|| kind_of_image(path))??;
    Some(Disc { kind, root: path.into() })
}

impl Disc {
    /// What `loadfile` opens, and the option that goes with it.
    pub fn command(&self) -> (String, (&'static str, String)) {
        let root = self.root.to_string_lossy().into_owned();
        match self.kind {
            Kind::Dvd => ("dvd://".into(), ("dvd-device", root)),
            Kind::BluRay => ("bd://".into(), ("bluray-device", root)),
            Kind::Files => (root, ("demuxer", "+libarchive".into())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_discs() {
        let dir = std::env::temp_dir().join(format!("kplayer-discs-{}", std::process::id()));
        let (dvd, blu) = (dir.join("Ταινία"), dir.join("Άλλη"));
        std::fs::create_dir_all(dvd.join("VIDEO_TS")).unwrap();
        std::fs::create_dir_all(blu.join("BDMV")).unwrap();
        std::fs::write(dvd.join(r"VIDEO_TS\VIDEO_TS.IFO"), "").unwrap();
        let image = |name: &str, volume: &str, inside: &[u8]| {
            let mut bytes = vec![0; 0x20000];
            bytes[0x8001..][..volume.len()].copy_from_slice(volume.as_bytes());
            bytes[0x18000..][..inside.len()].copy_from_slice(inside);
            std::fs::write(dir.join(name), bytes).unwrap();
            at(&dir.join(name)).map(|d| d.kind)
        };
        let images = [
            image("a.iso", "CD001", b"VIDEO_TS"),
            image("b.ISO", "NSR03", b"\0B\0D\0M\0V"),
            image("c.iso", "CD001", b"FILM.AVI"),
            image("d.iso", "", b"VIDEO_TS"),
            image("e.mkv", "CD001", b"VIDEO_TS"),
        ];
        let of = |path: &Path| at(path).map(|d| (d.kind, d.root));
        let found = [of(&dvd), of(&dvd.join("VIDEO_TS")), of(&dvd.join(r"VIDEO_TS\VIDEO_TS.IFO")), of(&blu.join("bdmv")), of(&dir)];
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(images, [Some(Kind::Dvd), Some(Kind::BluRay), Some(Kind::Files), None, None]);
        let is_dvd = Some((Kind::Dvd, dvd.clone()));
        assert_eq!(found, [is_dvd.clone(), is_dvd.clone(), is_dvd, Some((Kind::BluRay, blu)), None]);
    }

    #[test]
    fn a_folder_is_named_after_its_film() {
        assert_eq!(title(Path::new(r"D:\Ταινία (1960)\VIDEO_TS")).as_deref(), Some("Ταινία (1960)"));
        assert_eq!(title(Path::new(r"E:\BDMV")).as_deref(), Some("Blu-ray"));
        assert_eq!(title(Path::new(r"D:\Ταινία")), None);
    }
}
