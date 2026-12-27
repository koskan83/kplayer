//! Reads m3u lists, with the additions that the lists of channels use.

/// One address of a list, and what the list says about it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Entry {
    pub name: String,
    pub tvg_id: String,
    pub logo: String,
    pub group: String,
    pub url: String,
    pub user_agent: String,
    pub referrer: String,
    pub quality: String,
    pub geo_blocked: bool,
    pub part_time: bool,
}

/// Whether it is the playlist of one stream, not a list of channels.
pub fn is_one_stream(text: &str) -> bool {
    ["#EXT-X-STREAM-INF", "#EXT-X-TARGETDURATION", "#EXT-X-MEDIA-SEQUENCE"].iter().any(|t| text.contains(t))
}

pub fn parse(text: &str) -> Vec<Entry> {
    let mut entries = Vec::new();
    let mut next = Entry::default();
    for line in text.trim_start_matches('\u{FEFF}').lines().map(str::trim).filter(|l| !l.is_empty()) {
        if let Some(info) = line.strip_prefix("#EXTINF:") {
            next = read_info(info);
        } else if let Some(option) = line.strip_prefix("#EXTVLCOPT:") {
            if let Some((name, value)) = option.split_once('=') {
                set_header(&mut next, name, value);
            }
        } else if let Some(group) = line.strip_prefix("#EXTGRP:") {
            if next.group.is_empty() {
                next.group = group.trim().into();
            }
        } else if !line.starts_with('#') {
            let mut entry = std::mem::take(&mut next);
            read_address(&mut entry, line);
            if is_playable(&entry.url) {
                entries.push(entry);
            }
        }
    }
    entries
}

fn is_playable(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once("://") else { return false };
    let known = ["http", "https", "rtmp", "rtsp", "udp"].iter().any(|s| scheme.eq_ignore_ascii_case(s));
    known && !rest.is_empty() && !is_page(rest)
}

/// A page with a player, not a stream.
fn is_page(rest: &str) -> bool {
    let host = rest.split(['/', '?', ':']).next().unwrap_or("").to_ascii_lowercase();
    ["youtube.com", "youtu.be", "twitch.tv", "dailymotion.com", "dai.ly", "facebook.com"]
        .iter()
        .any(|page| host.strip_suffix(page).is_some_and(|before| before.is_empty() || before.ends_with('.')))
}

/// `-1 tvg-id="…" group-title="…",Name (1080p) [Geo-blocked]`
fn read_info(info: &str) -> Entry {
    let mut entry = Entry::default();
    let mut rest = info;
    let title = loop {
        let Some(stop) = rest.find(['=', ',']) else { break "" };
        let (before, after) = (&rest[..stop], &rest[stop + 1..]);
        if rest.as_bytes()[stop] == b',' {
            break after;
        }
        let Some(quoted) = after.strip_prefix('"') else {
            rest = after;
            continue;
        };
        let Some((value, after)) = quoted.split_once('"') else { break "" };
        let name = before.rsplit(char::is_whitespace).next().unwrap_or("");
        match name.to_ascii_lowercase().as_str() {
            "tvg-id" => entry.tvg_id = value.trim().into(),
            "tvg-logo" => entry.logo = value.trim().into(),
            "group-title" => entry.group = value.trim().into(),
            name => set_header(&mut entry, name, value),
        }
        rest = after;
    };
    read_title(&mut entry, title);
    // The list of someone has "hhttps://".
    if !entry.logo.starts_with("http://") && !entry.logo.starts_with("https://") {
        entry.logo = entry.logo.find("https://").map(|i| entry.logo[i..].to_string()).unwrap_or_default();
    }
    entry
}

/// Takes the marks out of the name.
fn read_title(entry: &mut Entry, title: &str) {
    let mut name = title.trim().to_string();
    for (mark, field) in [("[geo-blocked]", &mut entry.geo_blocked), ("[not 24/7]", &mut entry.part_time)] {
        if let Some(i) = name.to_ascii_lowercase().find(mark) {
            name.replace_range(i..i + mark.len(), "");
            *field = true;
        }
    }
    entry.geo_blocked |= name.contains('Ⓖ');
    name.retain(|c| !('Ⓐ'..='ⓩ').contains(&c));
    let quality = |t: &str| t.strip_suffix(['p', 'i']).is_some_and(|n| (3..=4).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_digit()));
    let place = name.match_indices('(').find_map(|(i, _)| {
        let end = i + name[i..].find(')')?;
        quality(&name[i + 1..end]).then_some((i, end))
    });
    if let Some((from, to)) = place {
        entry.quality = name[from + 1..to].into();
        name.replace_range(from..=to, "");
    }
    entry.name = name.split_whitespace().collect::<Vec<_>>().join(" ");
}

fn set_header(entry: &mut Entry, name: &str, value: &str) {
    // A line end would add headers of its own.
    let value: String = value.trim().trim_matches('"').chars().filter(|c| !c.is_control()).collect();
    match name.trim().to_ascii_lowercase().as_str() {
        "http-user-agent" | "user-agent" => entry.user_agent = value,
        "http-referrer" | "http-referer" | "referer" | "referrer" => entry.referrer = value,
        _ => {}
    }
}

/// `https://…/a.m3u8|User-Agent=…&Referer=…`
fn read_address(entry: &mut Entry, line: &str) {
    let (url, headers) = line.split_once('|').unwrap_or((line, ""));
    entry.url = url.trim().into();
    for (name, value) in headers.split('&').filter_map(|h| h.split_once('=')) {
        set_header(entry, name, &unescaped(value));
    }
}

fn unescaped(text: &str) -> String {
    let (mut bytes, mut rest) = (Vec::new(), text.as_bytes());
    while let Some((first, after)) = rest.split_first() {
        let code = after.get(..2).filter(|_| *first == b'%').and_then(|h| std::str::from_utf8(h).ok());
        match code.and_then(|h| u8::from_str_radix(h, 16).ok()) {
            Some(byte) => {
                bytes.push(byte);
                rest = &after[2..];
            }
            None => {
                bytes.push(*first);
                rest = after;
            }
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_the_lists_say() {
        let list = "\u{FEFF}#EXTM3U x-tvg-url=\"a, b\"\r\n\
            #EXTINF:-1 tvg-id=\"ANT1.gr@SD\" tvg-logo=\"https://a/x,y.png\" http-referrer=\"http://r\" group-title=\"Entertainment\",ANT1, Greece (1080p) [Geo-blocked]\r\n\
            #EXTVLCOPT:http-user-agent=Chrome 1=2\r\n\
            https://a/Ant1.m3u8\r\n\r\n\
            #EXTINF:-1,Plain [Not 24/7]\n#EXTGRP:Mine\nhttp://b/x|User-Agent=My%20TV%0d%0aX: y&Referer=http://c/\n\
            #EXTINF:-1 tvg-logo=\"hhttps://i/l.png\",ERT 1 Ⓖ\nrtmp://c/live\n\
            http://no.name/x.ts\n";
        let e = parse(list);
        assert_eq!(e.len(), 4);
        assert_eq!(e[0], Entry {
            name: "ANT1, Greece".into(),
            tvg_id: "ANT1.gr@SD".into(),
            logo: "https://a/x,y.png".into(),
            group: "Entertainment".into(),
            url: "https://a/Ant1.m3u8".into(),
            user_agent: "Chrome 1=2".into(),
            referrer: "http://r".into(),
            quality: "1080p".into(),
            geo_blocked: true,
            part_time: false,
        });
        assert_eq!((e[1].name.as_str(), e[1].group.as_str(), e[1].part_time), ("Plain", "Mine", true));
        assert_eq!((e[1].url.as_str(), e[1].user_agent.as_str(), e[1].referrer.as_str()), ("http://b/x", "My TVX: y", "http://c/"));
        assert_eq!((e[2].name.as_str(), e[2].logo.as_str(), e[2].geo_blocked), ("ERT 1", "https://i/l.png", true));
        assert_eq!((e[3].name.as_str(), e[3].url.as_str()), ("", "http://no.name/x.ts"));
    }

    #[test]
    fn takes_only_addresses_of_streams() {
        for bad in [
            "file:///etc/passwd", "C:\\a.ts", "../a.ts", "smb://x/y", "edl://x", "av://lavfi:x", "https://www.youtube.com/@x/live",
            "https://YouTu.be/1", "https://www.twitch.tv/x", "http://",
        ] {
            assert!(parse(&format!("#EXTINF:-1,x\n{bad}\n#EXTINF:-1,y\nhttp://ok/1")).len() == 1, "{bad}");
        }
        assert!(is_playable("https://notyoutube.com/x"));
        assert!(is_one_stream("#EXTM3U\n#EXT-X-TARGETDURATION:4\n"));
    }

    #[test]
    fn broken_lines_do_no_harm() {
        for text in ["#EXTINF:", "#EXTINF:-1 a=\"b", "#EXTINF:-1 a=b,c", "#EXTVLCOPT:x", "x|y%", "http://a|User-Agent=%é%2"] {
            parse(&format!("{text}\nhttp://ok/1"));
        }
        assert_eq!(parse("#EXTINF:-1 a=b,c\nhttp://ok/1")[0].name, "c");
    }
}
