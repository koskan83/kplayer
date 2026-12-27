//! What is known of the Greek channels: their names, their order and what they show.

use crate::m3u::Entry;

pub const NATIONAL: &str = "Εθνικά";
pub const NEWS: &str = "Ειδήσεις";
pub const REGIONAL: &str = "Περιφερειακά";
pub const KIDS: &str = "Παιδικά";
pub const MUSIC: &str = "Μουσική";
pub const SPORTS: &str = "Αθλητικά";
pub const RELIGIOUS: &str = "Θρησκευτικά";
pub const CYPRUS: &str = "Κύπρος";
pub const OTHER: &str = "Άλλα";

/// In the order that they are shown.
pub const GROUPS: [&str; 9] = [NATIONAL, NEWS, REGIONAL, KIDS, MUSIC, SPORTS, RELIGIOUS, CYPRUS, OTHER];

/// Key, name and group. The national ones are in the usual order.
const KNOWN: [(&str, &str, &str); 47] = [
    ("ert1", "ΕΡΤ1", NATIONAL),
    ("ert2", "ΕΡΤ2", NATIONAL),
    ("ert3", "ΕΡΤ3", NATIONAL),
    ("ertnews", "ΕΡΤ News", NATIONAL),
    ("alpha", "Alpha", NATIONAL),
    ("ant1", "ANT1", NATIONAL),
    ("star", "Star", NATIONAL),
    ("skai", "ΣΚΑΪ", NATIONAL),
    ("open", "Open", NATIONAL),
    ("mega", "MEGA", NATIONAL),
    ("meganews", "MEGA News", NATIONAL),
    ("mak", "Μακεδονία TV", NATIONAL),
    ("vouli", "Βουλή Τηλεόραση", NATIONAL),
    ("ertcosmos", "ΕΡΤ Cosmos", NATIONAL),
    ("action24", "Action 24", NEWS),
    ("alert", "Alert TV", NEWS),
    ("euronewsgreek", "Euronews", NEWS),
    ("extrapronews", "Extra ProNews", NEWS),
    ("kontra", "Kontra", NEWS),
    ("naftemporiki", "Ναυτεμπορική TV", NEWS),
    ("one", "One Channel", NEWS),
    ("pronews", "Pronews TV", NEWS),
    ("zougla", "Zougla TV", NEWS),
    ("ertkids", "ΕΡΤ Kids", KIDS),
    ("mad", "MAD TV", MUSIC),
    ("nrg91", "NRG 91", MUSIC),
    ("ertsports1", "ΕΡΤ Sports 1", SPORTS),
    ("ertsports2", "ΕΡΤ Sports 2", SPORTS),
    ("ertsports3", "ΕΡΤ Sports 3", SPORTS),
    ("ertsports4", "ΕΡΤ Sports 4", SPORTS),
    ("4e", "4E", RELIGIOUS),
    ("ecclesia", "Ecclesia TV", RELIGIOUS),
    ("lychnos", "Λύχνος", RELIGIOUS),
    ("cy-rik1", "ΡΙΚ 1", CYPRUS),
    ("cy-rik2", "ΡΙΚ 2", CYPRUS),
    ("cy-rik", "ΡΙΚ HD", CYPRUS),
    ("cy-riksat", "ΡΙΚ Sat", CYPRUS),
    ("cy-ant1", "ANT1 Κύπρου", CYPRUS),
    ("cy-omega", "Omega", CYPRUS),
    ("cy-sigma", "Sigma", CYPRUS),
    ("cy-vouli", "Βουλή Κύπρου", CYPRUS),
    ("cy-ertcosmos", "ΕΡΤ Cosmos Κύπρου", CYPRUS),
    ("bluesky", "Blue Sky", OTHER),
    ("high", "High TV", OTHER),
    ("starinternational", "Star International", OTHER),
    ("ena", "ENA Channel", OTHER),
    ("hellenic", "Hellenic TV", OTHER),
];

/// The same channel under other names.
const ALIASES: [(&str, &str); 6] = [
    ("makedonia", "mak"),
    ("hellenicparliament", "vouli"),
    ("91nrg", "nrg91"),
    ("ertworld", "ertcosmos"),
    ("openbeyond", "open"),
    ("deltaevros", "delta"),
];

/// Addresses that do not belong to those who broadcast: relays of pay television, gateways of
/// other people, and links with someone's token.
const NOT_THEIRS: [&str; 5] = ["omxx.net", "5.57.74.130", "213.7.216.229", "dev.aftermind.xyz", "canlitv.fun"];

/// From abroad, but free and for Greeks.
const GUESTS: [&str; 3] = ["hellenictv.uk", "btltv.nl", "euronewsgreek.fr"];

/// "ERTNews.gr@HD" is "ertnews.gr".
fn station(entry: &Entry) -> String {
    entry.tvg_id.split('@').next().unwrap_or("").to_lowercase()
}

fn is_cypriot(entry: &Entry) -> bool {
    station(entry).ends_with(".cy")
}

/// Whether a channel of the public lists is freely broadcast in Greece or Cyprus, by its own people.
pub fn is_free(entry: &Entry) -> bool {
    let station = station(entry);
    let host = entry.url.split_once("://").map_or("", |(_, r)| r).split(['/', ':', '?']).next().unwrap_or("");
    let theirs = !NOT_THEIRS.iter().any(|bad| host == *bad || host.ends_with(&format!(".{bad}")));
    theirs && (station.ends_with(".gr") || station.ends_with(".cy") || GUESTS.contains(&station.as_str()))
}

/// The same for every way that a name is written: "AlphaTV", "Alpha TV (Greece) HD".
pub fn key(entry: &Entry) -> String {
    let name = without_country(&entry.name).to_lowercase();
    let words = name.split(|c: char| !c.is_alphanumeric()).filter(|w| !matches!(*w, "channel" | "hd" | "sd" | "fhd"));
    let cypriot = is_cypriot(entry);
    let words = words.filter(|w| !(cypriot && *w == "cyprus"));
    let joined: String = words.collect();
    let short = joined.replace("tv", "");
    let short = if short.is_empty() { joined } else { short };
    let key = if cypriot { format!("cy-{short}") } else { short };
    ALIASES.iter().find(|(other, _)| *other == key).map_or(key.clone(), |(_, same)| same.to_string())
}

/// "TRT (Greece)" is "TRT" here.
fn without_country(name: &str) -> &str {
    name.trim_end().strip_suffix("(Greece)").map_or(name, str::trim_end)
}

/// Place among all known channels. Those not known come later, by name.
pub fn place(key: &str) -> usize {
    KNOWN.iter().position(|(k, ..)| *k == key).unwrap_or(KNOWN.len())
}

pub fn name(key: &str, entry: &Entry) -> String {
    KNOWN.iter().find(|(k, ..)| *k == key).map_or_else(|| without_country(&entry.name).into(), |(_, name, _)| name.to_string())
}

/// `category` is what the lists say, in English: "Animation;Kids".
pub fn group(key: &str, entry: &Entry, category: &str) -> &'static str {
    if let Some((.., group)) = KNOWN.iter().find(|(k, ..)| *k == key) {
        return group;
    }
    let is = |what: &str| category.split(';').any(|c| c.trim() == what);
    if is("Religious") {
        RELIGIOUS
    } else if is_cypriot(entry) {
        CYPRUS
    } else if is("Kids") || is("Animation") {
        KIDS
    } else if is("Music") {
        MUSIC
    } else if is("Sports") {
        SPORTS
    } else if is("Movies") || is("Shop") || !station(entry).ends_with(".gr") {
        OTHER
    } else {
        // Also those under "News": they are small towns with a news programme.
        REGIONAL
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, id: &str, url: &str) -> Entry {
        Entry { name: name.into(), tvg_id: id.into(), url: url.into(), ..Default::default() }
    }

    #[test]
    fn one_key_for_every_spelling() {
        for (names, key_wanted) in [
            (vec!["AlphaTV", "Alpha TV"], "alpha"),
            (vec!["TV Creta", "Creta"], "creta"),
            (vec!["TV 100 (Greece)", "TV 100"], "100"),
            (vec!["Epirus TV1", "Epirus TV 1"], "epirus1"),
            (vec!["NRG 91", "91NRG"], "nrg91"),
            (vec!["Star Channel (Greece)", "Star"], "star"),
            (vec!["Vouli TV", "Hellenic Parliament TV"], "vouli"),
            (vec!["Open TV HD", "Open TV"], "open"),
            (vec!["ERT 1"], "ert1"),
            (vec!["TV"], "tv"),
        ] {
            for name in names {
                assert_eq!(key(&entry(name, "x.gr", "")), key_wanted, "{name}");
            }
        }
        assert_eq!(key(&entry("Vouli TV", "VouliTV.cy@SD", "")), "cy-vouli");
        assert_eq!(key(&entry("ANT1 Cyprus", "ANT1Cyprus.cy@SD", "")), "cy-ant1");
    }

    #[test]
    fn leaves_out_what_is_not_free() {
        let free = |id: &str, url: &str| is_free(&entry("x", id, url));
        assert!(free("ERT1.gr", "https://ert-live.siliconweb.com/a.mpd"));
        assert!(free("HellenicTV.uk@SD", "https://l5.cloudskep.com/x"));
        assert!(!free("DisneyChannelEMEA.uk@SD", "https://a/x"));
        assert!(!free("MadTV.gr@SD", "http://edge02.cdn.omxx.net/live/mad_hd/index.m3u8"));
        assert!(!free("RIK1.cy@SD", "http://213.7.216.229:8888/udp/239.23.0.1:1234"));
    }

    #[test]
    fn groups() {
        let group = |name: &str, id: &str, category: &str| {
            let e = entry(name, id, "");
            super::group(&key(&e), &e, category)
        };
        assert_eq!(group("Corfu Channel", "CorfuChannel.gr", "News"), REGIONAL);
        assert_eq!(group("ERT Kids", "ERTKids.gr", ""), KIDS);
        assert_eq!(group("Panik TV", "PanikTV.gr", "Music"), MUSIC);
        assert_eq!(group("Sat 7 Kids", "Sat7Kids.cy", "Kids;Religious"), RELIGIOUS);
        assert_eq!(group("BRT 1", "BRT1.cy", "Undefined"), CYPRUS);
        assert_eq!(group("Groovy TV", "GroovyTV.gr", "Movies"), OTHER);
        assert!(place("ert1") < place("ant1") && place("ant1") < place("skai"));
    }
}
