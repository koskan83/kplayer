//! Fetches the lists, keeps copies of them and makes one list out of all.

use crate::m3u::{self, Entry};
use crate::{Answer, Channel, ME, greek};
use kplayer_fetch::{Error, agent};
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

const FRESH: Duration = Duration::from_secs(24 * 60 * 60);
/// The lists of some services have tens of thousands of lines.
const LIMIT: u64 = 40 << 20;

/// Large channels of other countries that also play in Greece. They come with the program: the public
/// lists have thousands, and among them relays of pay television. Only addresses that the stations
/// or their distributors give to everyone belong here, and none that is closed to other countries.
const ABROAD: &str = "kplayer:abroad";
const ABROAD_LIST: &str = include_str!("abroad.m3u");

/// A public list. The first one that knows a channel is trusted more.
#[derive(Debug, Clone, PartialEq)]
pub struct BuiltIn {
    /// For the user.
    pub name: String,
    pub url: String,
}

pub fn built_in() -> Vec<BuiltIn> {
    [
        ("Ελλάδα (iptv-org)", "https://iptv-org.github.io/iptv/countries/gr.m3u"),
        ("Κύπρος (iptv-org)", "https://iptv-org.github.io/iptv/countries/cy.m3u"),
        ("Ελλάδα (Free-TV)", "https://raw.githubusercontent.com/Free-TV/IPTV/master/playlists/playlist_greece.m3u8"),
        ("Ξένα κανάλια", ABROAD),
    ]
    .map(|(name, url)| BuiltIn { name: name.into(), url: url.into() })
    .into()
}

pub fn all(built_in: &[BuiltIn], own: &[String], cache: &Path, refresh: bool) -> Answer {
    let own: Vec<&str> = own.iter().map(|l| l.trim()).filter(|l| !l.is_empty()).collect();
    let sources: Vec<(&str, String)> = built_in
        .iter()
        .map(|b| (b.url.as_str(), b.name.clone()))
        .chain(own.iter().map(|address| (*address, short_name(address))))
        .collect();
    let texts: Vec<_> = std::thread::scope(|s| {
        let started: Vec<_> = sources.iter().map(|(address, _)| s.spawn(|| read(address, cache, refresh))).collect();
        started.into_iter().map(|t| t.join().unwrap_or((None, Some("δεν διαβάζεται".into())))).collect()
    });
    let mut problems = Vec::new();
    let mut lists = Vec::new();
    for ((_, name), (text, problem)) in sources.iter().zip(texts) {
        problems.extend(problem.map(|p| format!("{name}: {p}.")));
        lists.push(text.unwrap_or_default());
    }
    let mut channels = public(&lists[..built_in.len()]);
    if built_in.iter().any(|b| b.url == ABROAD) {
        channels.extend(abroad());
    }
    channels.extend(of_the_user(&own, &lists[built_in.len()..]));
    Answer { channels, problems }
}

/// Without the rest of the address, where there may be a password.
fn short_name(address: &str) -> String {
    let name = match address.split_once("://") {
        Some((_, rest)) if is_web(address) => rest.split(['/', '?']).next().unwrap_or("").rsplit('@').next().unwrap_or(""),
        _ => address.rsplit(['/', '\\']).next().unwrap_or(address),
    };
    format!("Λίστα «{name}»")
}

fn is_web(address: &str) -> bool {
    let start = address.get(..8).unwrap_or(address).to_ascii_lowercase();
    start.starts_with("http://") || start.starts_with("https://")
}

/// The text of a list, and what the user should know.
fn read(address: &str, cache: &Path, refresh: bool) -> (Option<String>, Option<String>) {
    if address == ABROAD {
        return (None, None);
    }
    if !is_web(address) {
        let path = address.strip_prefix("file:///").unwrap_or(address);
        return match std::fs::File::open(path).map_err(|_| "το αρχείο δεν ανοίγει".to_string()).and_then(as_text) {
            Ok(text) => (Some(text), None),
            Err(e) => (None, Some(e)),
        };
    }
    let copy = cache.join(format!("{:016x}.m3u", hash(address)));
    let kept = || std::fs::read_to_string(&copy).ok();
    let age = std::fs::metadata(&copy).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
    if !refresh && age.is_some_and(|a| a < FRESH) && let Some(text) = kept() {
        return (Some(text), None);
    }
    match fetch(address) {
        Ok(text) => {
            keep(&text, &copy);
            (Some(text), None)
        }
        Err(e) => match kept() {
            // Yesterday's is as good, unless the user asked for a new one.
            Some(text) => (Some(text), refresh.then(|| format!("{e}, δείχνω την προηγούμενη"))),
            None => (None, Some(e)),
        },
    }
}

fn keep(text: &str, copy: &PathBuf) {
    let part = copy.with_added_extension("part");
    let _ = copy.parent().map(std::fs::create_dir_all);
    if std::fs::write(&part, text).and_then(|()| std::fs::rename(&part, copy)).is_err() {
        let _ = std::fs::remove_file(part);
    }
}

fn fetch(url: &str) -> Result<String, String> {
    let failed = |e: Error| match e {
        Error::Timeout(_) => "άργησε να απαντήσει",
        _ => "δεν απαντάει",
    };
    let mut response = agent(Some(Duration::from_secs(20))).get(url).header("User-Agent", ME).call().map_err(failed)?;
    if !response.status().is_success() {
        return Err(format!("απάντησε {}", response.status().as_u16()));
    }
    as_text(response.body_mut().as_reader())
}

fn as_text(from: impl Read) -> Result<String, String> {
    let mut bytes = Vec::new();
    from.take(LIMIT + 1).read_to_end(&mut bytes).map_err(|_| "δεν διαβάζεται")?;
    if bytes.len() as u64 > LIMIT {
        return Err("είναι πολύ μεγάλη".into());
    }
    let text = String::from_utf8_lossy(&bytes).into_owned();
    if !text.contains("#EXTM3U") && m3u::parse(&text).is_empty() {
        return Err("δεν είναι λίστα m3u".into());
    }
    Ok(text)
}

/// Always the same, also in later versions of Rust (FNV-1a).
fn hash(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

fn channel(id: String, name: String, group: String, e: Entry) -> Channel {
    Channel {
        id,
        name,
        group,
        logo: e.logo,
        url: e.url,
        user_agent: e.user_agent,
        referrer: e.referrer,
        quality: e.quality,
        geo_blocked: e.geo_blocked,
        part_time: e.part_time,
    }
}

/// One channel for each name, from all public lists.
fn public(lists: &[String]) -> Vec<Channel> {
    let mut keys = Vec::new();
    let mut same: HashMap<String, Vec<Entry>> = HashMap::new();
    for entry in lists.iter().flat_map(|l| m3u::parse(l)).filter(greek::is_free) {
        let key = greek::key(&entry);
        let entries = same.entry(key.clone()).or_default();
        if entries.is_empty() {
            keys.push(key);
        }
        entries.push(entry);
    }
    let mut channels: Vec<_> = keys
        .into_iter()
        .map(|key| {
            let entries = same.remove(&key).unwrap();
            // Only the first list tells what a channel shows; the others name the country there.
            let group = greek::group(&key, &entries[0], &entries[0].group);
            let place = greek::GROUPS.iter().position(|g| *g == group);
            let name = greek::name(&key, &entries[0]);
            ((place, greek::place(&key), name.to_lowercase()), channel(key, name, group.into(), best(entries)))
        })
        .collect();
    channels.sort_by(|a, b| a.0.cmp(&b.0));
    channels.into_iter().map(|(_, c)| c).collect()
}

/// In the order of the file.
fn abroad() -> Vec<Channel> {
    let one = |e: Entry| channel(format!("abroad-{}", e.tvg_id), e.name.clone(), e.group.clone(), e);
    m3u::parse(ABROAD_LIST).into_iter().map(one).collect()
}

fn host(url: &str) -> &str {
    url.split_once("://").map_or("", |(_, r)| r).split('/').next().unwrap_or("")
}

/// The best address, and what the others know better.
fn best(entries: Vec<Entry>) -> Entry {
    let lines = |e: &Entry| e.quality.trim_end_matches(['p', 'i']).parse::<u32>().unwrap_or(0);
    let points = |e: &Entry| (!e.part_time, lines(e), e.url.starts_with("https://"));
    // Of equals, the first.
    let mut best = entries.iter().rev().max_by_key(|e| points(e)).cloned().unwrap_or_default();
    for other in &entries {
        if best.logo.is_empty() {
            best.logo.clone_from(&other.logo);
        }
        // The same place, but nobody on the way can change it. Android also refuses plain http.
        if other.url.strip_prefix("https").is_some_and(|rest| best.url.strip_prefix("http") == Some(rest)) {
            best.url.clone_from(&other.url);
        }
        // Not every list marks it.
        best.geo_blocked |= other.geo_blocked && host(&other.url) == host(&best.url);
    }
    best
}

/// As the user has them: nothing is left out or merged, only the same address is not shown twice.
fn of_the_user(addresses: &[&str], lists: &[String]) -> Vec<Channel> {
    let (mut urls, mut ids) = (HashSet::new(), HashMap::<String, u32>::new());
    let mut groups = Vec::new();
    let mut channels = Vec::new();
    for (address, text) in addresses.iter().zip(lists) {
        let entries = if is_web(address) && m3u::is_one_stream(text) {
            // The address of one channel.
            vec![Entry { url: address.to_string(), ..Default::default() }]
        } else {
            m3u::parse(text)
        };
        for mut entry in entries {
            if !urls.insert(entry.url.clone()) {
                continue;
            }
            if entry.name.is_empty() {
                entry.name = host(&entry.url).rsplit('@').next().unwrap_or("").into();
            }
            let group = if entry.group.is_empty() { "Οι λίστες μου".to_string() } else { entry.group.clone() };
            if !groups.contains(&group) {
                groups.push(group.clone());
            }
            let id = format!("own-{}", entry.name.to_lowercase());
            let count = ids.entry(id.clone()).and_modify(|n| *n += 1).or_insert(1);
            let id = if *count == 1 { id } else { format!("{id}-{count}") };
            let name = entry.name.clone();
            channels.push(channel(id, name, group, entry));
        }
    }
    let place: HashMap<_, _> = groups.iter().enumerate().map(|(i, g)| (g.as_str(), i)).collect();
    channels.sort_by_cached_key(|c| (place.get(c.group.as_str()).copied(), c.name.to_lowercase()));
    channels
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channels_from_abroad_are_complete() {
        let all = abroad();
        assert_eq!(all.len(), ABROAD_LIST.matches("#EXTINF").count(), "an address is not playable");
        let different = |f: fn(&Channel) -> &str| all.iter().map(f).collect::<HashSet<_>>().len();
        assert_eq!((different(|c| &c.id), different(|c| &c.name), different(|c| &c.url)), (all.len(), all.len(), all.len()));
        assert!(all.iter().all(|c| c.id.len() > "abroad-".len() && !c.group.is_empty() && !c.geo_blocked));
        // Android refuses plain http.
        assert!(all.iter().all(|c| c.url.starts_with("https://")));
        // The page makes a section wherever the group changes for the first time.
        let mut groups: Vec<_> = all.iter().map(|c| &c.group).collect();
        groups.dedup();
        assert_eq!(groups.len(), different(|c| &c.group));
    }

    #[test]
    fn channels_from_abroad_need_no_internet_and_come_after_the_greek() {
        let list = [BuiltIn { name: "x".into(), url: ABROAD.into() }];
        let answer = super::all(&list, &[], Path::new("/no/such"), true);
        assert_eq!((answer.channels, answer.problems.len()), (abroad(), 0));
        assert_eq!(built_in().last().unwrap().url, ABROAD);
    }
}
