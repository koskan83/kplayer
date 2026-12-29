//! Names of tracks that can be read: "Αγγλικά · SDH" instead of "eng" or "srt".

/// Two letters, all three-letter codes, and the names that files and servers use.
const LANGUAGES: [(&str, &str, &[&str]); 36] = [
    ("el", "Ελληνικά", &["ell", "gre", "gr", "greek", "ελληνικά", "ελληνικα"]),
    ("en", "Αγγλικά", &["eng", "english"]),
    ("fr", "Γαλλικά", &["fre", "fra", "french", "français"]),
    ("de", "Γερμανικά", &["ger", "deu", "german", "deutsch"]),
    ("es", "Ισπανικά", &["spa", "spanish", "español"]),
    ("it", "Ιταλικά", &["ita", "italian", "italiano"]),
    ("pt", "Πορτογαλικά", &["por", "portuguese", "português"]),
    ("nl", "Ολλανδικά", &["dut", "nld", "dutch"]),
    ("ru", "Ρωσικά", &["rus", "russian"]),
    ("uk", "Ουκρανικά", &["ukr", "ukrainian"]),
    ("tr", "Τουρκικά", &["tur", "turkish"]),
    ("sq", "Αλβανικά", &["alb", "sqi", "albanian"]),
    ("bg", "Βουλγαρικά", &["bul", "bulgarian"]),
    ("ro", "Ρουμανικά", &["rum", "ron", "romanian"]),
    ("sr", "Σερβικά", &["srp", "scc", "serbian"]),
    ("hr", "Κροατικά", &["hrv", "scr", "croatian"]),
    ("sl", "Σλοβενικά", &["slv", "slovenian"]),
    ("sk", "Σλοβακικά", &["slo", "slk", "slovak"]),
    ("cs", "Τσεχικά", &["cze", "ces", "czech"]),
    ("pl", "Πολωνικά", &["pol", "polish"]),
    ("hu", "Ουγγρικά", &["hun", "hungarian"]),
    ("sv", "Σουηδικά", &["swe", "swedish"]),
    ("no", "Νορβηγικά", &["nor", "nob", "nb", "nno", "norwegian"]),
    ("da", "Δανικά", &["dan", "danish"]),
    ("fi", "Φινλανδικά", &["fin", "finnish"]),
    ("is", "Ισλανδικά", &["ice", "isl", "icelandic"]),
    ("he", "Εβραϊκά", &["heb", "iw", "hebrew"]),
    ("ar", "Αραβικά", &["ara", "arabic"]),
    ("fa", "Περσικά", &["per", "fas", "persian"]),
    ("hi", "Χίντι", &["hin", "hindi"]),
    ("ja", "Ιαπωνικά", &["jpn", "japanese"]),
    ("ko", "Κορεατικά", &["kor", "korean"]),
    ("zh", "Κινεζικά", &["chi", "zho", "chinese"]),
    ("th", "Ταϊλανδικά", &["tha", "thai"]),
    ("vi", "Βιετναμικά", &["vie", "vietnamese"]),
    ("id", "Ινδονησιακά", &["ind", "indonesian"]),
];

/// Words that say how a track is stored, not what it is.
const NOISE: [&str; 24] = [
    "srt", "subrip", "ass", "ssa", "vtt", "webvtt", "sub", "sup", "smi", "ttml", "pgs", "pgssub", "hdmv_pgs_subtitle",
    "dvdsub", "vobsub", "dvd_subtitle", "mov_text", "utf-8", "utf8", "external", "default", "und", "undefined", "unknown",
];

/// The Greek name for a code like "el", "ell" or "en-US", or an English name.
pub fn language(code: &str) -> Option<&'static str> {
    let code = code.trim().to_lowercase();
    let main = code.split(['-', '_']).next().unwrap_or("");
    LANGUAGES.iter().find(|(two, _, others)| *two == main || others.contains(&main)).map(|(_, name, _)| *name)
}

/// A track as mpv describes it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Track {
    pub audio: bool,
    pub id: String,
    pub title: String,
    pub language: String,
    pub codec: String,
    pub channels: u32,
    /// From a file of its own.
    pub external: bool,
    pub forced: bool,
    pub selected: bool,
}

fn is_noise(word: &str) -> bool {
    NOISE.contains(&word.to_lowercase().as_str())
}

/// What the title says beyond the language and the format, and the language if it is there.
fn read_title(title: &str) -> (Vec<String>, Option<&'static str>) {
    let mut found = None;
    let mut parts = Vec::new();
    for part in title.replace(" - ", "\n").split(['\n', '(', ')', '[', ']', '·']) {
        let part = part.trim();
        // "Ταινία.el.srt", as mpv names a file.
        let stem = part.rsplit_once('.').filter(|(_, e)| is_noise(e)).map_or(part, |(stem, _)| stem);
        let stem = match stem.rsplit_once('.') {
            Some((rest, code)) if language(code).is_some() => {
                found = found.or(language(code));
                rest
            }
            _ => stem,
        };
        let mut words: Vec<_> = stem.split_whitespace().collect();
        // Codes of two letters can be words, like "no" and "is".
        while let Some(name) = words.first().filter(|w| words.len() == 1 || w.chars().count() > 3).and_then(|w| language(w)) {
            found = found.or(Some(name));
            words.remove(0);
        }
        if !words.iter().all(|w| is_noise(w)) {
            parts.push(words.join(" "));
        }
    }
    (parts, found)
}

fn codec(name: &str) -> &str {
    match name {
        "ac3" => "Dolby Digital",
        "eac3" => "Dolby Digital+",
        "truehd" => "TrueHD",
        "dts" => "DTS",
        "aac" => "AAC",
        "mp3" => "MP3",
        "flac" => "FLAC",
        "opus" => "Opus",
        "vorbis" => "Vorbis",
        _ if name.starts_with("pcm") => "PCM",
        _ => "",
    }
}

fn channels(count: u32) -> &'static str {
    match count {
        1 => "μονοφωνικός",
        2 => "στερεοφωνικός",
        6 => "5.1",
        8 => "7.1",
        _ => "",
    }
}

/// Dolby and the like, unless the title has said it.
fn sound(track: &Track, parts: &[String]) -> String {
    let said = parts.join(" ").to_lowercase();
    let brands = ["dolby", "ac3", "atmos", "truehd", "dts", "aac", "flac", "opus", "mp3"];
    let codec = if brands.iter().any(|b| said.contains(b)) { "" } else { codec(&track.codec) };
    let count = if ["5.1", "7.1", "2.0", "stereo", "mono"].iter().any(|c| said.contains(c)) { "" } else { channels(track.channels) };
    [codec, count].into_iter().filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
}

/// For the button: only the language. Of the sound nothing when it is not known.
pub fn short(track: &Track) -> String {
    let (parts, found) = read_title(&track.title);
    let name = language(&track.language).or(found).map(String::from);
    name.or_else(|| parts.into_iter().next()).unwrap_or_else(|| if track.audio { String::new() } else { fallback(track) })
}

fn fallback(track: &Track) -> String {
    match (track.audio, track.external) {
        (true, _) => format!("Ήχος {}", track.id),
        (false, true) => "Εξωτερικοί".into(),
        // mpv lists them for every channel, before any have come.
        (false, false) if track.codec == "eia_608" => "Κρυφοί υπότιτλοι (αν υπάρχουν)".into(),
        (false, false) => format!("Υπότιτλοι {}", track.id),
    }
}

/// For the lists.
pub fn full(track: &Track) -> String {
    let (mut parts, found) = read_title(&track.title);
    if track.audio {
        parts.push(sound(track, &parts));
    }
    if track.forced && !parts.iter().any(|p| p.to_lowercase().contains("forced")) {
        parts.push("μόνο για ξένα λόγια".into());
    }
    let name = match language(&track.language).or(found) {
        Some(name) => name.to_string(),
        // A code that is not in the list is better than nothing.
        None if !track.language.is_empty() && !is_noise(&track.language) => track.language.clone(),
        None if parts.iter().all(String::is_empty) || track.audio => fallback(track),
        None => String::new(),
    };
    parts.insert(0, name);
    parts.retain(|p| !p.is_empty());
    parts.join(" · ")
}

/// The same names get a number, so that they can be told apart.
pub fn all(tracks: &[Track]) -> Vec<String> {
    let names: Vec<_> = tracks.iter().map(full).collect();
    let number = |i: usize| names[..=i].iter().filter(|n| **n == names[i]).count();
    let numbered = (0..names.len()).map(|i| if number(i) > 1 { format!("{} ({})", names[i], number(i)) } else { names[i].clone() });
    numbered.collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sub(title: &str, language: &str) -> Track {
        Track { id: "2".into(), title: title.into(), language: language.into(), external: true, ..Default::default() }
    }

    #[test]
    fn languages_have_greek_names() {
        for code in ["el", "ell", "gre", "EL", "el-GR", "Greek"] {
            assert_eq!(language(code), Some("Ελληνικά"), "{code}");
        }
        assert_eq!(language("en_US"), Some("Αγγλικά"));
        assert_eq!((language(""), language("und"), language("srt")), (None, None, None));
    }

    #[test]
    fn subtitles_are_named_after_what_they_are() {
        assert_eq!(full(&sub("srt", "")), "Εξωτερικοί");
        assert_eq!(full(&sub("el.srt", "")), "Ελληνικά");
        assert_eq!(full(&sub("Greek - SUBRIP - External", "ell")), "Ελληνικά");
        assert_eq!(full(&sub("English (SDH) - Default", "eng")), "Αγγλικά · SDH");
        assert_eq!(full(&sub("English SDH", "eng")), "Αγγλικά · SDH");
        assert_eq!(full(&sub("Ελληνικά (SRT External)", "ell")), "Ελληνικά");
        assert_eq!(full(&sub("Μετάφραση (Gemini)", "el")), "Ελληνικά · Μετάφραση · Gemini");
        assert_eq!(full(&sub("Some.Film.2020.gr.srt", "")), "Ελληνικά · Some.Film.2020");
        assert_eq!(full(&sub("No signs", "eng")), "Αγγλικά · No signs");
        assert_eq!(full(&sub("", "xyz")), "xyz");
        let inside = Track { external: false, ..sub("", "") };
        assert_eq!(full(&inside), "Υπότιτλοι 2");
        assert_eq!(full(&Track { codec: "eia_608".into(), ..inside }), "Κρυφοί υπότιτλοι (αν υπάρχουν)");
        assert_eq!(full(&Track { forced: true, ..sub("", "en") }), "Αγγλικά · μόνο για ξένα λόγια");
    }

    #[test]
    fn sound_tells_its_kind_once() {
        let audio = Track { audio: true, id: "1".into(), codec: "ac3".into(), channels: 6, ..Default::default() };
        assert_eq!(full(&audio), "Ήχος 1 · Dolby Digital 5.1");
        let named = Track { title: "English - Dolby Digital - 5.1 - Default".into(), language: "eng".into(), ..audio.clone() };
        assert_eq!(full(&named), "Αγγλικά · Dolby Digital · 5.1");
        assert_eq!(short(&named), "Αγγλικά");
        assert_eq!(short(&audio), "");
    }

    #[test]
    fn same_names_are_numbered() {
        assert_eq!(all(&[sub("", "en"), sub("", "el"), sub("", "eng")]), ["Αγγλικά", "Ελληνικά", "Αγγλικά (2)"]);
    }
}
