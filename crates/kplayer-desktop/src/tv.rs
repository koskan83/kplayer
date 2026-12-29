//! The channels of the television page: which ones are shown, in what order, and what mpv is told.

use crate::pages::{Layout, Section};
use kplayer_jellyfin::Item;
use kplayer_tv::{Answer, Channel};
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// The kind of an item that is a channel, and what its id begins with.
pub const CHANNEL: &str = "Channel";
pub const ID: &str = "tv:";
/// A channel that shows nothing after this long is taken to be off.
pub const START_WITHIN: Duration = Duration::from_secs(20);
const WATCHED: &str = "Τελευταία που είδες";
/// Channels remembered as watched.
const LAST: usize = 12;

#[derive(Default)]
pub struct Tv {
    channels: Vec<Channel>,
    pub problems: Vec<String>,
    /// The lists have been asked for, and are not all there yet.
    pub loading: bool,
    /// They were here at least once.
    pub loaded: bool,
    /// Bumped to ignore an answer that was overtaken.
    pub asked: u64,
    pub filter: String,
    /// Those on screen when one was opened, for going to the next.
    pub order: Vec<String>,
}

/// The channel that is playing.
pub struct Airing {
    pub id: String,
    pub since: Instant,
    /// Since the last attempt; mpv needs a moment to begin.
    pub tried: Instant,
    /// There has been a picture or sound.
    pub started: bool,
    /// mpv could not open it.
    pub failed: bool,
    /// One refusal does not mean much: it has been tried again.
    pub again: bool,
}

/// Letters only by their sound, so that "σκαϊ", "ΣΚΑΪ" and "Skai" are the same.
fn plain(text: &str) -> String {
    let mut all = String::new();
    for c in text.to_lowercase().chars() {
        let sound = match c {
            'α' | 'ά' => "a",
            'β' => "v",
            'γ' => "g",
            'δ' => "d",
            'ε' | 'έ' => "e",
            'ζ' => "z",
            'η' | 'ή' | 'ι' | 'ί' | 'ϊ' | 'ΐ' | 'υ' | 'ύ' | 'ϋ' | 'ΰ' | 'y' => "i",
            'θ' => "th",
            'κ' => "k",
            'λ' => "l",
            'μ' => "m",
            'ν' => "n",
            'ξ' => "x",
            'ο' | 'ό' | 'ω' | 'ώ' => "o",
            'π' => "p",
            'ρ' => "r",
            'σ' | 'ς' => "s",
            'τ' => "t",
            'φ' => "f",
            'χ' => "ch",
            'ψ' => "ps",
            // Combining accents, which some lists have.
            '\u{300}'..='\u{36f}' => "",
            c if c.is_whitespace() || "-_.".contains(c) => " ",
            c => {
                all.push(c);
                continue;
            }
        };
        all.push_str(sound);
    }
    all.replace("ph", "f").replace("gk", "g").replace("mp", "b")
}

pub fn item(channel: &Channel) -> Item {
    let logo = Some(&channel.logo).filter(|l| l.starts_with("http://") || l.starts_with("https://"));
    Item {
        id: format!("{ID}{}", channel.id),
        name: Some(channel.name.clone()),
        kind: CHANNEL.into(),
        image_tags: logo.map(|l| HashMap::from([("Primary".to_string(), l.clone())])),
        ..Default::default()
    }
}

/// Where or when it can be seen, if not always.
pub fn note(channel: &Channel) -> &'static str {
    match channel {
        c if c.geo_blocked => "Μόνο στην Ελλάδα/Κύπρο",
        c if c.part_time => "Όχι όλη την ημέρα",
        _ => "",
    }
}

/// For the options that `loadfile` takes for one file. The length in front lets it have commas.
pub fn option(name: &str, value: &str) -> String {
    format!("{name}=%{}%{value}", value.len())
}

/// Only for this file, so that nothing of it is left for the next video. Many foreign channels have their
/// subtitles hidden in the picture (closed captions), and mpv shows those only when asked.
pub fn options(channel: &Channel) -> String {
    let mut all = vec![option("force-media-title", &channel.name), "keep-open=no".into(), "network-timeout=15".into(), "sub-create-cc-track=yes".into()];
    if !channel.user_agent.is_empty() {
        all.push(option("user-agent", &channel.user_agent));
    }
    if !channel.referrer.is_empty() {
        all.push(option("referrer", &channel.referrer));
    }
    all.join(",")
}

/// What to open. libmpv plays DASH, but after two or three such channels it plays nothing more until
/// it starts again. The servers of ERT give the same as HLS, which does not do that; `again` asks for
/// what the list says.
pub fn address(channel: &Channel, again: bool) -> String {
    match channel.url.strip_suffix("/index.mpd") {
        Some(start) if !again && start.contains("/bpk-tv/") => format!("{start}/index.m3u8"),
        _ => channel.url.clone(),
    }
}

/// `started`: it was playing and has stopped by itself.
pub fn problem(channel: &Channel, started: bool) -> String {
    if started {
        return format!("Η μετάδοση του καναλιού «{}» σταμάτησε.", channel.name);
    }
    let why = if channel.geo_blocked { " Παίζει μόνο στην Ελλάδα ή στην Κύπρο." } else { "" };
    format!("Το κανάλι «{}» δεν εκπέμπει τώρα.{why} Δοκίμασε ξανά αργότερα.", channel.name)
}

/// Puts a watched channel first.
pub fn note_watched(last: &mut Vec<String>, id: &str) {
    last.retain(|l| l != id);
    last.insert(0, id.into());
    last.truncate(LAST);
}

impl Tv {
    pub fn take(&mut self, answer: Answer) {
        self.loading = false;
        self.loaded = true;
        self.problems = answer.problems;
        // Without internet the old ones are better than none.
        if !answer.channels.is_empty() || self.problems.is_empty() {
            self.channels = answer.channels;
        }
    }

    pub fn len(&self) -> usize {
        self.channels.len()
    }

    /// By the id of its item.
    pub fn find(&self, item: &str) -> Option<&Channel> {
        let id = item.strip_prefix(ID)?;
        self.channels.iter().find(|c| c.id == id)
    }

    /// Those whose name or group has all the words.
    pub fn matching(&self, words: &str) -> Vec<Item> {
        let words = plain(words);
        let words: Vec<_> = words.split_whitespace().collect();
        if words.is_empty() {
            return Vec::new();
        }
        let good = |c: &&Channel| {
            let text = format!("{} {}", plain(&c.name), plain(&c.group));
            words.iter().all(|w| text.contains(w))
        };
        self.channels.iter().filter(good).map(item).collect()
    }

    /// What the page shows: favourites, last watched (one line of them), then the groups; or what is looked for.
    pub fn sections(&self, favourites: &[String], last: &[String], columns: usize) -> Vec<Section> {
        let section = |title: &str, items: Vec<Item>| Section { title: title.into(), layout: Layout::Channels, items };
        if !self.filter.trim().is_empty() {
            let found = self.matching(&self.filter);
            return if found.is_empty() { Vec::new() } else { vec![section("", found)] };
        }
        let these = |ids: &[String]| ids.iter().filter_map(|id| self.channels.iter().find(|c| c.id == *id)).map(item).collect::<Vec<_>>();
        let mut sections = vec![section("Αγαπημένα", these(favourites))];
        sections.push(section(WATCHED, these(last).into_iter().take(columns).collect()));
        for channel in &self.channels {
            let group = if channel.group.is_empty() { "Άλλα" } else { &channel.group };
            match sections[2..].iter_mut().find(|s| s.title == group) {
                Some(section) => section.items.push(item(channel)),
                None => sections.push(section(group, vec![item(channel)])),
            }
        }
        sections.retain(|s| !s.items.is_empty());
        sections
    }

    /// One line for the home page: favourites, then what was watched last.
    pub fn mine(&self, favourites: &[String], last: &[String], columns: usize) -> Vec<Item> {
        let mut found: Vec<&Channel> = Vec::new();
        for id in favourites.iter().chain(last) {
            if let Some(channel) = self.channels.iter().find(|c| c.id == *id).filter(|_| !found.iter().any(|f| f.id == *id)) {
                found.push(channel);
            }
        }
        found.into_iter().take(columns).map(item).collect()
    }

    /// The one after or before this in the list that was on screen; from the end it goes on at the start.
    pub fn beside(&self, item: &str, forward: bool) -> Option<String> {
        let there: Vec<_> = self.order.iter().filter(|id| self.find(id).is_some()).collect();
        let at = there.iter().position(|id| *id == item)?;
        let next = if forward { at + 1 } else { at + there.len() - 1 } % there.len();
        (next != at).then(|| there[next].clone())
    }
}

/// Every channel once, in the order of the page. Without those last watched: their order changes
/// with every channel, and the next one would be any.
pub fn order(sections: &[Section]) -> Vec<String> {
    let mut all: Vec<String> = Vec::new();
    for item in sections.iter().filter(|s| s.title != WATCHED).flat_map(|s| &s.items).filter(|i| i.kind == CHANNEL) {
        if !all.contains(&item.id) {
            all.push(item.id.clone());
        }
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tv(names: &[(&str, &str)]) -> Tv {
        let channel = |(name, group): &(&str, &str)| Channel { id: name.to_lowercase(), name: name.to_string(), group: group.to_string(), ..Default::default() };
        let mut tv = Tv::default();
        tv.take(Answer { channels: names.iter().map(channel).collect(), problems: Vec::new() });
        tv
    }

    fn names(items: &[Item]) -> Vec<&str> {
        items.iter().map(Item::title).collect()
    }

    #[test]
    fn finds_channels_however_they_are_written() {
        let tv = tv(&[("ERT1", "Εθνικά"), ("Σκάι", "Εθνικά"), ("Mega News", "Ειδήσεις"), ("Alpha TV", "Εθνικά")]);
        for (words, found) in [("ερτ", "ERT1"), ("skai", "Σκάι"), ("ΣΚΑΪ", "Σκάι"), ("μέγκα", "Mega News"), ("αλφα", "Alpha TV"), ("ειδησεις mega", "Mega News")] {
            assert_eq!(names(&tv.matching(words)), [found], "{words}");
        }
        assert!(tv.matching("  ").is_empty() && tv.matching("bbc").is_empty());
    }

    #[test]
    fn favourites_come_first_and_each_counts_once() {
        let mut tv = tv(&[("A", "Εθνικά"), ("B", "Ειδήσεις"), ("C", "Εθνικά"), ("D", "")]);
        let (favourites, last) = (["c".to_string(), "gone".into()], ["b".to_string(), "a".into()]);
        let sections = tv.sections(&favourites, &last, 1);
        let shown: Vec<_> = sections.iter().map(|s| (s.title.as_str(), names(&s.items))).collect();
        assert_eq!(
            shown,
            [("Αγαπημένα", vec!["C"]), ("Τελευταία που είδες", vec!["B"]), ("Εθνικά", vec!["A", "C"]), ("Ειδήσεις", vec!["B"]), ("Άλλα", vec!["D"])]
        );
        tv.order = order(&sections);
        assert_eq!(tv.order, ["tv:c", "tv:a", "tv:b", "tv:d"]);
        assert_eq!(tv.beside("tv:d", true).as_deref(), Some("tv:c"));
        assert_eq!(tv.beside("tv:c", false).as_deref(), Some("tv:d"));
        assert_eq!(tv.beside("tv:c", true).as_deref(), Some("tv:a"));
        assert_eq!(tv.beside("tv:x", true), None);
    }

    #[test]
    fn options_keep_commas_and_letters() {
        let channel = Channel { name: "Κανάλι, 1".into(), user_agent: "A (B, C)".into(), ..Default::default() };
        assert_eq!(options(&channel), "force-media-title=%15%Κανάλι, 1,keep-open=no,network-timeout=15,sub-create-cc-track=yes,user-agent=%8%A (B, C)");
    }

    #[test]
    fn asks_for_hls_where_there_is_one() {
        let at = |url: &str| Channel { url: url.into(), ..Default::default() };
        let ert = at("https://a.gr/bpk-tv/ERT1/default/index.mpd");
        assert_eq!(address(&ert, false), "https://a.gr/bpk-tv/ERT1/default/index.m3u8");
        assert_eq!(address(&ert, true), ert.url);
        assert_eq!(address(&at("https://a.gr/x/index.mpd"), false), "https://a.gr/x/index.mpd");
    }

    #[test]
    fn home_has_each_of_mine_once() {
        let tv = tv(&[("a", ""), ("b", ""), ("c", "")]);
        let ids = |names: &[&str]| -> Vec<String> {
            names.iter().filter_map(|n| tv.channels.iter().find(|c| c.name == *n)).map(|c| c.id.clone()).collect()
        };
        let mine = |favourites: &[&str], last: &[&str], columns| {
            tv.mine(&ids(favourites), &ids(last), columns).iter().map(|i| i.title().to_string()).collect::<String>()
        };
        assert_eq!(mine(&["c"], &["a", "c"], 5), "ca");
        assert_eq!(mine(&["c", "b"], &["a"], 2), "cb");
        assert_eq!(mine(&[], &[], 5), "");
    }

    #[test]
    fn remembers_the_last_ones() {
        let mut last = vec!["a".to_string(), "b".into()];
        note_watched(&mut last, "b");
        assert_eq!(last, ["b", "a"]);
        (0..20).for_each(|n| note_watched(&mut last, &n.to_string()));
        assert_eq!((last.len(), last[0].as_str()), (LAST, "19"));
    }

    #[test]
    fn old_channels_stay_when_the_lists_do_not_come() {
        let mut tv = tv(&[("A", "")]);
        tv.take(Answer { channels: Vec::new(), problems: vec!["χωρίς σύνδεση".into()] });
        assert_eq!((tv.len(), tv.problems.len()), (1, 1));
    }
}
