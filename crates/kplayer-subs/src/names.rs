//! What the names of video and subtitle files say.

use crate::Query;

const VIDEO: [&str; 53] = [
    "mkv", "mk3d", "webm", "mp4", "m4v", "mov", "qt", "avi", "divx", "wmv", "asf", "flv", "f4v", "ts", "m2ts", "mts", "m2t",
    "tp", "trp", "mpg", "mpeg", "mpe", "m1v", "m2v", "vob", "evo", "mod", "tod", "vro", "ogv", "ogm", "3gp", "3g2", "rm",
    "rmvb", "mxf", "gxf", "nut", "nuv", "nsv", "wtv", "amv", "ivf", "y4m", "mj2", "mjpg", "mjpeg",
    "bik", "smk", "insv", "lrv", "iso", "strm",
];
const TEXT: [&str; 6] = ["srt", "ass", "ssa", "vtt", "sub", "zip"];

/// Words that only release names have. The title ends before the first one.
const JUNK: [&str; 62] = [
    "360p", "480p", "540p", "576p", "720p", "1080p", "1080i", "1440p", "2160p", "4320p", "4k", "uhd", "bluray", "bdrip",
    "brrip", "bdremux", "remux", "webrip", "webdl", "hdtv", "pdtv", "dsr", "dvdrip", "dvdscr", "dvd5", "dvd9", "hdrip",
    "hddvd", "hdcam", "telesync", "x264", "x265", "h264", "h265", "hevc", "xvid", "divx", "avc", "av1", "10bit", "8bit",
    "hdr", "hdr10", "sdr", "dts", "dtshd", "truehd", "atmos", "aac", "ac3", "eac3", "ddp5", "dd5", "aac2", "aac5", "flac",
    "repack", "unrated", "remastered", "imax", "nf", "amzn",
];

/// A run of letters and digits, in small letters, and where it is.
struct Word {
    start: usize,
    end: usize,
    text: String,
}

fn words(name: &str) -> Vec<Word> {
    let mut words: Vec<Word> = Vec::new();
    let mut open = false;
    for (i, c) in name.char_indices() {
        if !c.is_alphanumeric() {
            open = false;
            continue;
        }
        if !open {
            words.push(Word { start: i, end: i, text: String::new() });
        }
        open = true;
        let word = words.last_mut().unwrap();
        word.end = i + c.len_utf8();
        word.text.extend(c.to_lowercase());
    }
    words
}

/// Without accents: "Σεζόν" and "ΣΕΖΟΝ" are the same word.
fn plain(c: char) -> char {
    match c {
        'ά' => 'α',
        'έ' => 'ε',
        'ή' => 'η',
        'ί' | 'ϊ' | 'ΐ' => 'ι',
        'ό' => 'ο',
        'ύ' | 'ϋ' | 'ΰ' => 'υ',
        'ώ' => 'ω',
        'ς' => 'σ',
        'à'..='å' => 'a',
        'ç' => 'c',
        'è'..='ë' => 'e',
        'ì'..='ï' => 'i',
        'ñ' => 'n',
        'ò'..='ö' => 'o',
        'ù'..='ü' => 'u',
        c => c,
    }
}

/// Only what counts when two titles are compared.
pub fn key(title: &str) -> String {
    let title = title.replace('&', " and ");
    title.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).map(plain).collect()
}

pub fn is_greek(text: &str) -> bool {
    text.chars().any(|c| matches!(c, 'Ͱ'..='Ͽ' | 'ἀ'..='῿'))
}

/// The name without the ending of a video or subtitle file.
pub fn stem(name: &str) -> &str {
    match name.rsplit_once('.') {
        Some((stem, end)) if VIDEO.iter().chain(&TEXT).any(|e| end.eq_ignore_ascii_case(e)) => stem,
        _ => name,
    }
}

fn is_video_file(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(_, end)| VIDEO.iter().any(|e| end.eq_ignore_ascii_case(e)))
}

/// The digits at the start as a number, and the rest.
fn number(text: &str, longest: usize) -> Option<(i32, &str)> {
    let end = text.find(|c: char| !c.is_ascii_digit()).unwrap_or(text.len());
    if end > longest {
        return None;
    }
    Some((text[..end].parse().ok()?, &text[end..]))
}

fn whole_number(text: &str, longest: usize) -> Option<i32> {
    number(text, longest).filter(|(_, rest)| rest.is_empty()).map(|(n, _)| n)
}

/// "e02", "ep02", "e02e03", "e02v2".
fn episode_word(text: &str) -> Option<i32> {
    let (n, rest) = number(text.strip_prefix("ep").or(text.strip_prefix('e'))?, 4)?;
    (rest.is_empty() || rest.starts_with(['e', 'v'])).then_some(n)
}

/// Season and episode, if they are written at word `i`.
fn code_at(words: &[Word], i: usize) -> Option<(Option<i32>, Option<i32>)> {
    // Greek letters look the same, and "Κ" is for "κύκλος".
    let latin = |i: usize| {
        let word: String = words.get(i).map(|w| w.text.chars().map(plain).collect()).unwrap_or_default();
        let coded = word.contains(|c: char| c.is_ascii_digit());
        if coded { word.replace(['σ', 'κ'], "s").replace('ε', "e") } else { word }
    };
    let (word, next) = (latin(i), latin(i + 1));
    let is_season = |w: &str| matches!(w, "season" | "σεζον" | "κυκλοσ");
    let is_episode = |w: &str| matches!(w, "episode" | "ep" | "επεισοδιο" | "επ");
    if let Some((season, rest)) = word.strip_prefix('s').and_then(|w| number(w, 4)) {
        if rest.is_empty() {
            let episode = episode_word(&next).or_else(|| is_episode(&next).then(|| whole_number(&latin(i + 2), 4)).flatten());
            return Some((Some(season), episode));
        }
        return episode_word(rest).map(|e| (Some(season), Some(e)));
    }
    if let Some((season, rest)) = number(&word, 2) {
        // Not "1920x1080".
        if let Some(episode) = rest.strip_prefix('x').filter(|e| i > 0 || e.len() >= 2).and_then(|e| whole_number(e, 3)) {
            return Some((Some(season), Some(episode)));
        }
    }
    if is_season(&word) {
        let season = whole_number(&next, 2)?;
        let episode = is_episode(&latin(i + 2)).then(|| whole_number(&latin(i + 3), 4)).flatten();
        return Some((Some(season), episode));
    }
    if is_episode(&word) {
        return whole_number(&next, 4).map(|e| (None, Some(e)));
    }
    // "e02" on its own.
    let digits = word.trim_start_matches("ep").trim_start_matches('e').len();
    (i > 0 && digits >= 2).then(|| episode_word(&word)).flatten().map(|e| (None, Some(e)))
}

fn is_junk(words: &[Word], i: usize) -> bool {
    let (word, next) = (words[i].text.as_str(), words.get(i + 1).map_or("", |w| w.text.as_str()));
    match word {
        // Also words of titles, when alone.
        "web" => matches!(next, "dl" | "rip") || JUNK.contains(&next),
        "blu" => next == "ray",
        "hd" => next == "dvd",
        _ => JUNK.contains(&word),
    }
}

fn year(word: &str) -> Option<i32> {
    whole_number(word, 4).filter(|y| (1900..=2035).contains(y))
}

/// Dots stand for spaces, but not in "Mr. Robot".
fn title(text: &str) -> String {
    let mut title = text.replace('_', " ");
    if !title.contains(' ') || title.matches('.').count() > title.matches(' ').count() {
        title = title.replace('.', " ");
    }
    // A bracket or a dash that led to what was cut off.
    let title = title.trim_start_matches([' ', '-', '–', '—']).trim_end_matches([' ', '-', '–', '—', '(', '[', '{', ',', ':', ';', '|', '·']);
    title.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn parse(name: &str) -> Query {
    let mut rest = name.trim();
    if is_video_file(rest) {
        rest = stem(rest.rsplit(['/', '\\']).next().unwrap_or(rest));
    }
    let mut group = false;
    while let Some((_, after)) = rest.strip_prefix('[').and_then(|r| r.split_once(']')) {
        let after = after.trim_start_matches([' ', '_', '.', '-']);
        if words(after).is_empty() {
            break;
        }
        (rest, group) = (after, true);
    }
    let words = words(rest);
    let mut query = Query { file_name: name.trim().into(), languages: vec!["el".into(), "en".into()], ..Default::default() };
    let code = (0..words.len()).find_map(|i| Some((i, code_at(&words, i)?)));
    let junk = (1..words.len()).find(|i| is_junk(&words, *i));
    let mut end = junk.unwrap_or(words.len());
    if let Some((i, (season, episode))) = code {
        (query.season, query.episode) = (season, episode);
        end = end.min(i);
    } else if group {
        // "[Group] Name - 05 (1080p)"
        let dash = |i: &usize| rest[..words[*i].start].trim_end().ends_with('-');
        if let Some(i) = (1..end).rev().find(|i| dash(i) && (2..=3).contains(&words[*i].text.len()) && whole_number(&words[*i].text, 3).is_some()) {
            query.episode = whole_number(&words[i].text, 3);
            end = i;
        }
    }
    // The last one: "2001 A Space Odyssey 1968". The first word is never the year.
    if let Some(i) = (1..end).rev().find(|i| year(&words[*i].text).is_some()) {
        query.year = year(&words[i].text);
        end = i;
    }
    if query.episode.is_some() {
        query.season = query.season.or(Some(1));
    }
    let cut = words.get(end).map_or(rest.len(), |w| w.start);
    query.title = title(&rest[..cut]);
    if query.title.is_empty() {
        query.title = title(rest);
    }
    query
}

/// What tells the copies of one film apart.
#[derive(Debug, Default, PartialEq)]
pub struct Release {
    group: Option<String>,
    source: Option<&'static str>,
    resolution: Option<String>,
}

impl Release {
    pub fn read(name: &str) -> Self {
        let name = stem(name.trim());
        let words = words(name);
        let source = |i: usize| {
            let next = words.get(i + 1).map_or("", |w| w.text.as_str());
            Some(match words[i].text.as_str() {
                "hddvd" => "hddvd",
                "hd" if next == "dvd" => "hddvd",
                "blu" if next == "ray" => "bluray",
                "bluray" | "bdrip" | "brrip" | "bdremux" | "remux" => "bluray",
                "webrip" | "webdl" => "web",
                "web" if is_junk(&words, i) => "web",
                "hdtv" | "pdtv" | "dsr" => "tv",
                "dvdrip" | "dvd5" | "dvd9" => "dvd",
                _ => return None,
            })
        };
        let resolution = |w: &Word| match w.text.as_str() {
            "4k" | "uhd" => Some("2160p".to_string()),
            t => t.strip_suffix(['p', 'i']).and_then(|n| n.parse::<u32>().ok()).filter(|n| (240..=4320).contains(n)).map(|n| format!("{n}p")),
        };
        // A dash is also in the names of films.
        let known = (0..words.len()).any(|i| is_junk(&words, i));
        let group = name.rsplit_once('-').map(|(_, end)| end.split(['[', ' ']).next().unwrap_or("").to_lowercase());
        let is_group = |g: &String| {
            known && !g.is_empty() && !matches!(g.as_str(), "dl" | "ray" | "rip" | "dvd" | "hd") && !JUNK.contains(&g.as_str()) && !g.contains('.')
        };
        Self {
            group: group.filter(is_group),
            source: (0..words.len()).find_map(source),
            resolution: words.iter().find_map(resolution),
        }
    }

    pub fn is_known(&self) -> bool {
        self.group.is_some() || self.source.is_some()
    }

    /// The same copy, as far as the names tell.
    pub fn same(&self, other: &Self) -> bool {
        fn agree<T: PartialEq>(a: &Option<T>, b: &Option<T>) -> bool {
            a.is_none() || b.is_none() || a == b
        }
        self.group.is_some()
            && self.group == other.group
            && agree(&self.source, &other.source)
            && agree(&self.resolution, &other.resolution)
    }

    /// How close they are when they are not the same. The source matters most: it decides the timing.
    pub fn likeness(&self, other: &Self) -> u8 {
        fn both<T: PartialEq>(a: &Option<T>, b: &Option<T>) -> u8 {
            (a.is_some() && a == b).into()
        }
        4 * both(&self.source, &other.source) + 2 * both(&self.group, &other.group) + both(&self.resolution, &other.resolution)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_names() {
        let cases = [
            ("Breaking.Bad.S01E02.720p.BluRay.x264-GRP.mkv", "Breaking Bad", None, Some((1, 2))),
            ("Breaking Bad 1x02", "Breaking Bad", None, Some((1, 2))),
            ("breaking bad season 1 episode 2", "breaking bad", None, Some((1, 2))),
            ("Breaking.Bad.S01.E02.WEB-DL.mkv", "Breaking Bad", None, Some((1, 2))),
            ("The Matrix (1999) [1080p]", "The Matrix", Some(1999), None),
            ("The.Matrix.1999.1080p.HDDVD.x264-hV.mkv", "The Matrix", Some(1999), None),
            ("C:\\Ταινίες\\Κυνόδοντας (2009).mkv", "Κυνόδοντας", Some(2009), None),
            ("Το Νησί - Σεζόν 1 Επεισόδιο 5.mp4", "Το Νησί", None, Some((1, 5))),
            ("Το.Νησί.Σ01Ε05.mkv", "Το Νησί", None, Some((1, 5))),
            ("Στο Παρά Πέντε ΕΠΕΙΣΟΔΙΟ 12", "Στο Παρά Πέντε", None, Some((1, 12))),
            ("[SubsPlease] Sousou no Frieren - 05 (1080p) [ABCD].mkv", "Sousou no Frieren", None, Some((1, 5))),
            ("2001 A Space Odyssey 1968.mkv", "2001 A Space Odyssey", Some(1968), None),
            ("Blade.Runner.2049.2017.2160p.UHD.mkv", "Blade Runner 2049", Some(2017), None),
            ("1917.2019.BluRay.mkv", "1917", Some(2019), None),
            ("Doctor.Who.2005.S05E01.HDTV.mkv", "Doctor Who", Some(2005), Some((5, 1))),
            ("Charlotte's Web 2006", "Charlotte's Web", Some(2006), None),
            ("Mr. Robot s02e03", "Mr. Robot", None, Some((2, 3))),
            ("24.S01E01.mkv", "24", None, Some((1, 1))),
            ("Fahrenheit 9/11", "Fahrenheit 9/11", None, None),
            ("Spider-Man", "Spider-Man", None, None),
            ("holiday 1920x1080.mp4", "holiday 1920x1080", None, None),
            ("[REC]", "[REC]", None, None),
        ];
        for (name, title, year, code) in cases {
            let q = Query::parse(name);
            assert_eq!((q.title.as_str(), q.year, q.season.zip(q.episode)), (title, year, code), "{name}");
            assert_eq!((q.file_name.as_str(), q.languages.join(",")), (name, "el,en".into()));
        }
        assert_eq!(Query::parse("").title, "");
    }

    #[test]
    fn labels() {
        let label = |name| Query::parse(name).label();
        assert_eq!(label("breaking bad 1x2"), "breaking bad S01E02");
        assert_eq!(label("Breaking.Bad.S01E02.mkv"), "Breaking Bad S01E02");
        assert_eq!((label("The Matrix 1999"), label("Matrix")), ("The Matrix (1999)".into(), "Matrix".into()));
    }

    #[test]
    fn compares_releases() {
        let video = Release::read("Breaking.Bad.S01E02.720p.BluRay.x264-REWARD.mkv");
        assert!(video.same(&Release::read("Breaking.Bad.S01.720p.BluRay.X264-REWARD")));
        assert!(!video.same(&Release::read("Breaking.Bad.S01E02.720p.WEB-DL.X264-REWARD")));
        assert!(!video.same(&Release::read("Breaking.Bad.S01E02.720p.BluRay.X264-OTHER")));
        assert!(video.likeness(&Release::read("a.BluRay-X")) > video.likeness(&Release::read("a.720p.HDTV-X")));
        for plain in ["Spider-Man", "The Matrix", "Film.WEB-DL.mkv"] {
            assert_eq!(Release::read(plain).group, None, "{plain}");
        }
    }
}
