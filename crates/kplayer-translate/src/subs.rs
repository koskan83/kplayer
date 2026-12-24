//! Reads subtitle files (SRT, WebVTT, ASS) and writes SRT.

/// One subtitle: when it is shown, and its text without codes.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Cue {
    /// Milliseconds.
    pub start: u64,
    pub end: u64,
    /// Lines separated by `\n`.
    pub text: String,
    /// The whole of it is in italics.
    pub italic: bool,
    /// Shown at the top, usually to keep clear of text in the picture.
    pub top: bool,
}

/// Subtitle files are UTF-8, UTF-16 with a mark in front, or old Western European text.
pub fn decode(bytes: &[u8]) -> String {
    let wide = |rest: &[u8], unit: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = rest.chunks_exact(2).map(|c| unit([c[0], c[1]])).collect();
        String::from_utf16_lossy(&units)
    };
    match bytes {
        [0xff, 0xfe, rest @ ..] => return wide(rest, u16::from_le_bytes),
        [0xfe, 0xff, rest @ ..] => return wide(rest, u16::from_be_bytes),
        _ => {}
    }
    match std::str::from_utf8(bytes) {
        Ok(text) => text.trim_start_matches('\u{feff}').to_string(),
        // Windows has quotes and dashes where Latin-1 has nothing.
        Err(_) => bytes
            .iter()
            .map(|b| match b {
                0x80 => '€',
                0x85 => '…',
                0x91 | 0x92 => '\'',
                0x93 | 0x94 => '"',
                0x96 | 0x97 => '–',
                b => char::from(*b),
            })
            .collect(),
    }
}

/// `1:02:03,450`, `02:03.45` and the like, in milliseconds.
fn time(text: &str) -> Option<u64> {
    let text = text.trim();
    let (whole, fraction) = text.split_once([',', '.']).unwrap_or((text, "0"));
    let mut seconds = 0u64;
    for part in whole.split(':') {
        seconds = seconds.checked_mul(60)?.checked_add(part.trim().parse().ok()?)?;
    }
    let digits: String = fraction.chars().take_while(char::is_ascii_digit).chain("000".chars()).take(3).collect();
    seconds.checked_mul(1000)?.checked_add(digits.parse().ok()?)
}

/// Takes the codes out of a text. ASS puts them in braces, the others in angle brackets.
pub fn cue(start: u64, end: u64, raw: &str) -> Option<Cue> {
    let raw = raw.replace("\\N", "\n").replace("\\n", "\n").replace("\\h", " ");
    let (mut text, mut codes) = (String::new(), String::new());
    let mut rest = raw.as_str();
    while let Some(at) = rest.find(['{', '<']) {
        let close = if rest[at..].starts_with('{') { '}' } else { '>' };
        let Some(length) = rest[at..].find(close) else { break };
        let inside = &rest[at + 1..at + length];
        let is_code = match close {
            '}' => inside.starts_with('\\'),
            _ => inside.starts_with(|c: char| c == '/' || c.is_ascii_alphanumeric()),
        };
        text.push_str(&rest[..at]);
        if is_code {
            // Where the first code stands tells whether it covers the whole text.
            if text.trim().is_empty() {
                codes.push_str(inside);
                codes.push(' ');
            }
        } else {
            text.push_str(&rest[at..=at + length]);
        }
        rest = &rest[at + length + 1..];
    }
    text.push_str(rest);
    // Drawings are coordinates, not words.
    if codes.split('\\').any(|c| c.starts_with('p') && c[1..].starts_with(|d: char| ('1'..='9').contains(&d))) {
        return None;
    }
    for (entity, c) in [("&lt;", "<"), ("&gt;", ">"), ("&nbsp;", " "), ("&lrm;", ""), ("&rlm;", ""), ("&amp;", "&")] {
        text = text.replace(entity, c);
    }
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    if lines.is_empty() || end <= start {
        return None;
    }
    Some(Cue {
        start,
        end,
        text: lines.join("\n"),
        italic: codes.split([' ', '\\']).any(|c| c == "i" || c == "i1"),
        top: ["an7", "an8", "an9"].iter().any(|c| codes.contains(c)),
    })
}

/// The nine values in front of the text of an ASS line; the text itself may contain commas.
pub fn ass_text(line: &str) -> Option<&str> {
    line.splitn(9, ',').nth(8)
}

fn parse_ass(text: &str) -> Vec<Cue> {
    let lines = text.lines().filter_map(|l| l.trim_start().strip_prefix("Dialogue:"));
    lines
        .filter_map(|line| {
            let mut parts = line.splitn(10, ',');
            let (start, end) = (time(parts.nth(1)?)?, time(parts.next()?)?);
            cue(start, end, parts.nth(6)?)
        })
        .collect()
}

fn parse_blocks(text: &str) -> Vec<Cue> {
    let mut cues = Vec::new();
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        let Some((start, end)) = line.split_once("-->") else { continue };
        // WebVTT writes settings after the time.
        let mut after = end.split_whitespace();
        let times = time(start).zip(after.next().and_then(time));
        let top = after.any(|s| s.strip_prefix("line:").is_some_and(|v| v.starts_with(['0', '1', '2'])));
        let block: Vec<&str> = lines.by_ref().take_while(|l| !l.trim().is_empty()).collect();
        let found = times.and_then(|(start, end)| cue(start, end, &block.join("\n")));
        cues.extend(found.map(|c| Cue { top: c.top || top && text.starts_with("WEBVTT"), ..c }));
    }
    cues
}

pub fn parse(text: &str) -> Vec<Cue> {
    let ass = text.contains("[Events]") && text.contains("Dialogue:");
    tidy(if ass { parse_ass(text) } else { parse_blocks(text) })
}

/// In order of time. Effects made of the same words several times over are kept once.
pub fn tidy(mut cues: Vec<Cue>) -> Vec<Cue> {
    cues.sort_by_key(|c| c.start);
    cues.dedup_by(|b, a| a.text == b.text && a.start == b.start);
    cues
}

fn clock(ms: u64) -> String {
    format!("{:02}:{:02}:{:02},{:03}", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000)
}

/// Uses the translation of a cue where there is one.
pub fn write(cues: &[Cue], translated: impl Fn(usize) -> Option<String>) -> String {
    let mut out = String::new();
    for (i, c) in cues.iter().enumerate() {
        let text = translated(i).unwrap_or_else(|| c.text.clone());
        let text = if c.italic { format!("<i>{text}</i>") } else { text };
        let place = if c.top { "{\\an8}" } else { "" };
        out.push_str(&format!("{}\n{} --> {}\n{place}{text}\n\n", i + 1, clock(c.start), clock(c.end)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(cues: &[Cue]) -> Vec<&str> {
        cues.iter().map(|c| c.text.as_str()).collect()
    }

    #[test]
    fn reads_srt_and_writes_it_back() {
        let source = "\u{feff}1\r\n00:00:01,500 --> 00:00:03,000\r\n<i>Hello,\r\nworld</i>\r\n\r\n2\r\n01:00:00,000 --> 01:00:01,000\r\n{\\an8}Tom & <b>Jerry</b>\r\n";
        let cues = parse(&decode(source.as_bytes()));
        assert_eq!(texts(&cues), ["Hello,\nworld", "Tom & Jerry"]);
        assert_eq!((cues[0].start, cues[0].end, cues[0].italic, cues[0].top), (1500, 3000, true, false));
        assert_eq!((cues[1].start, cues[1].italic, cues[1].top), (3_600_000, false, true));
        let out = write(&cues, |i| (i == 0).then(|| "Γεια".to_string()));
        assert!(out.starts_with("1\n00:00:01,500 --> 00:00:03,000\n<i>Γεια</i>\n\n2\n01:00:00,000"));
        assert_eq!(parse(&out)[1], cues[1]);
    }

    #[test]
    fn reads_webvtt() {
        let cues = parse("WEBVTT\n\nNOTE x\n\nid\n00:01.000 --> 00:02.000 line:10% align:center\n<v Ann>Hi &amp; bye</v>\n");
        assert_eq!(texts(&cues), ["Hi & bye"]);
        assert!(cues[0].top);
    }

    #[test]
    fn reads_ass() {
        let head = "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n";
        let line = |start: &str, text: &str| format!("Dialogue: 0,{start},0:00:09.00,Default,,0,0,0,,{text}\n");
        let all = [
            line("0:00:05.00", "{\\i1}Well, yes{\\i0}"),
            line("0:00:02.50", "One\\NTwo {why}"),
            line("0:00:03.00", "{\\p1}m 0 0 l 5 5"),
            line("0:00:05.00", "{\\pos(1,2)}Well, yes"),
        ];
        let cues = parse(&(head.to_string() + &all.concat()));
        assert_eq!(texts(&cues), ["One\nTwo {why}", "Well, yes"]);
        assert_eq!(cues[0].start, 2500);
        assert!(cues[1].italic);
    }

    #[test]
    fn understands_old_encodings() {
        assert_eq!(decode(b"It\x92s caf\xe9"), "It's café");
        assert_eq!(decode(&[0xff, 0xfe, b'H', 0, b'i', 0]), "Hi");
    }

    #[test]
    fn damaged_files_give_nothing() {
        assert_eq!(parse("oops --> no\ntext\n\n9:9 -->\n"), []);
        assert_eq!(parse("00:00:05,000 --> 00:00:01,000\nbackwards\n"), []);
        assert_eq!(time("99999999999999999:00:00"), None);
    }
}
