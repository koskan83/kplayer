//! The sites, one after the other. What goes wrong is told without addresses: they may hold a key.

use crate::file::{LIMIT, TOO_LARGE};
use crate::names::{self, Release};
use crate::{Answer, Found, Keys, Query};
use kplayer_fetch::{Agent, Error, agent};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use std::collections::HashSet;
use std::io::Read;
use std::time::{Duration, Instant};

/// For the whole search.
const PATIENCE: Duration = Duration::from_secs(18);
/// For finding the IMDb id, so that something is left for the subtitles.
const FOR_TITLE: Duration = Duration::from_secs(7);
const MOST: usize = 60;
const MOST_PER_LANGUAGE: usize = 40;
const ME: &str = "kplayer v0.5";

const OPEN: &str = "OpenSubtitles";
const OPEN_COM: &str = "OpenSubtitles.com";
const SUBDL: &str = "SubDL";

const SILENT: &str = "δεν απαντάει";
const STRANGE: &str = "απάντησε κάτι που δεν διαβάζεται";
const BAD_KEY: &str = "το κλειδί δεν έγινε δεκτό";
const ENOUGH: &str = "δεν δίνει άλλα για την ώρα, ξεπεράστηκε το όριο";

/// Where the sites are, without a slash at the end. Tests put stand-ins here.
#[derive(Debug, Clone, PartialEq)]
pub struct Sites {
    /// Finds the IMDb id of a title.
    pub titles: String,
    /// The one that needs no key.
    pub open: String,
    pub opensubtitles: String,
    pub subdl: String,
    pub subdl_files: String,
}

impl Default for Sites {
    fn default() -> Self {
        Self {
            titles: "https://v3-cinemeta.strem.io".into(),
            open: "https://opensubtitles-v3.strem.io".into(),
            opensubtitles: "https://api.opensubtitles.com/api/v1".into(),
            subdl: "https://api.subdl.com/api/v1".into(),
            subdl_files: "https://dl.subdl.com".into(),
        }
    }
}

/// What a site has, before it is put in order.
struct Candidate {
    found: Found,
    /// The site's own name of the release, when it is not the name of the file.
    release: String,
    /// Pictures a second, times 1000. Tells apart two of the same name.
    fps: u64,
}

/// Season and episode.
type Code = (i32, i32);
type Result<T> = std::result::Result<T, String>;

fn failure(e: Error) -> String {
    match e {
        Error::Timeout(_) => "άργησε να απαντήσει".into(),
        _ => SILENT.into(),
    }
}

fn check(status: u16) -> Result<()> {
    match status {
        200..=299 => Ok(()),
        401 | 403 => Err(BAD_KEY.into()),
        406 | 429 => Err(ENOUGH.into()),
        status => Err(format!("απάντησε {status}")),
    }
}

fn get<T: DeserializeOwned>(agent: &Agent, url: &str, query: &[(&str, String)], key: &str) -> Result<T> {
    let mut request = agent.get(url).header("User-Agent", ME);
    if !key.is_empty() {
        request = request.header("Api-Key", key);
    }
    for (name, value) in query {
        request = request.query(name, value);
    }
    let mut response = request.call().map_err(failure)?;
    check(response.status().as_u16())?;
    response.body_mut().read_json().map_err(|_| STRANGE.into())
}

/// A file, but not more than subtitles can be.
fn bytes(agent: &Agent, url: &str, query: &[(&str, String)]) -> Result<Vec<u8>> {
    let mut request = agent.get(url).header("User-Agent", ME);
    for (name, value) in query {
        request = request.query(name, value);
    }
    let mut response = request.call().map_err(failure)?;
    check(response.status().as_u16())?;
    let mut bytes = Vec::new();
    response.body_mut().as_reader().take(LIMIT + 1).read_to_end(&mut bytes).map_err(|_| SILENT)?;
    if bytes.len() as u64 > LIMIT { Err(TOO_LARGE.into()) } else { Ok(bytes) }
}

fn escaped(text: &str) -> String {
    let keep = |b: u8| b.is_ascii_alphanumeric() || b"-_~".contains(&b);
    text.bytes().map(|b| if keep(b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// The sites do not agree on how languages are written.
fn two_letters(language: &str) -> String {
    let language = language.trim().to_lowercase();
    match language.as_str() {
        "ell" | "gre" | "greek" => "el",
        "eng" | "english" => "en",
        "fra" | "fre" | "french" => "fr",
        "deu" | "ger" | "german" => "de",
        "spa" | "spanish" => "es",
        "ita" | "italian" => "it",
        "por" | "portuguese" => "pt",
        "tur" | "turkish" => "tr",
        "rus" | "russian" => "ru",
        "bul" | "bulgarian" => "bg",
        "sqi" | "alb" | "albanian" => "sq",
        "ron" | "rum" | "romanian" => "ro",
        "nld" | "dut" | "dutch" => "nl",
        "pol" | "polish" => "pl",
        other => other,
    }
    .into()
}

#[derive(Deserialize)]
struct Titles {
    #[serde(default)]
    metas: Vec<Title>,
}

#[derive(Deserialize)]
struct Title {
    id: String,
    #[serde(default)]
    name: String,
    /// "2008" or "2008–2013"
    #[serde(rename = "releaseInfo", default)]
    years: Option<String>,
}

#[derive(Deserialize)]
struct OpenList {
    #[serde(default)]
    subtitles: Vec<Open>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct Open {
    id: serde_json::Value,
    url: String,
    lang: String,
    subtitle_file_name: Option<String>,
    movie_release_name: Option<String>,
    release_group: Option<String>,
    fps_milli: Option<u64>,
}

#[derive(Deserialize)]
struct ComList {
    #[serde(default)]
    data: Vec<ComEntry>,
}

#[derive(Deserialize)]
struct ComEntry {
    attributes: Com,
}

#[derive(Deserialize)]
struct Com {
    language: Option<String>,
    release: Option<String>,
    fps: Option<f64>,
    #[serde(default)]
    files: Vec<ComFile>,
}

#[derive(Deserialize)]
struct ComFile {
    file_id: u64,
    file_name: Option<String>,
}

#[derive(Deserialize)]
struct ComLink {
    link: String,
}

#[derive(Deserialize)]
struct SubdlList {
    #[serde(default)]
    subtitles: Vec<Subdl>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Subdl {
    release_name: Option<String>,
    name: Option<String>,
    language: Option<String>,
    lang: Option<String>,
    url: String,
    episode_from: Option<i32>,
    episode_end: Option<i32>,
}

/// How well a title fits; nothing for one that does not.
fn fit(title: &Title, query: &Query) -> Option<i32> {
    let (have, want) = (names::key(&title.name), names::key(&query.title));
    // "Wonder Woman 1984": the year was part of the title.
    if query.year.is_some_and(|y| have == format!("{want}{y}")) {
        return Some(7);
    }
    let mut points = if have == want {
        4
    } else if names::is_greek(&query.title) || have.contains(&want) {
        // The site finds Greek titles, but answers with the English name.
        1
    } else {
        0
    };
    let year: Option<i32> = title.years.as_deref().and_then(|y| y.get(..4)).and_then(|y| y.parse().ok());
    if let (Some(have), Some(want)) = (year, query.year) {
        points += match (have - want).abs() {
            0 => 2,
            1 if points > 0 => 1,
            // The year in the name of an episode may be that of the season.
            _ if query.is_series() => 0,
            _ => -4,
        };
    }
    (points > 0).then_some(points)
}

impl Sites {
    pub(crate) fn search(&self, query: &Query, keys: &Keys) -> Answer {
        let end = Instant::now() + PATIENCE;
        let mut query = query.clone();
        if query.title.trim().is_empty() && query.imdb.is_none() {
            return Answer { found: Vec::new(), problems: vec!["Γράψε έναν τίτλο.".into()] };
        }
        let mut lost = None;
        if query.imdb.as_deref().and_then(imdb_number).is_none() {
            match self.imdb(&query, &agent(Some(FOR_TITLE))) {
                Ok(id) => query.imdb = Some(id),
                Err(e) => (query.imdb, lost) = (None, Some(e)),
            }
        }
        let web = agent(Some(end.saturating_duration_since(Instant::now())));
        let (query, web) = (&query, &web);
        let (com_key, subdl_key) = (keys.opensubtitles.trim(), keys.subdl.trim());
        let answers = std::thread::scope(|s| {
            let mut asked = vec![(
                OPEN,
                s.spawn(move || match lost {
                    Some(e) => Err(e),
                    None => self.open(query, web),
                }),
            )];
            if !com_key.is_empty() {
                asked.push((OPEN_COM, s.spawn(|| self.com(query, com_key, web))));
            }
            if !subdl_key.is_empty() {
                asked.push((SUBDL, s.spawn(|| self.subdl(query, subdl_key, web))));
            }
            asked.into_iter().map(|(name, a)| (name, a.join().unwrap_or(Err(STRANGE.into())))).collect::<Vec<_>>()
        });
        let (mut candidates, mut problems) = (Vec::new(), Vec::new());
        for (name, answer) in answers {
            match answer {
                Ok(some) => candidates.extend(some),
                Err(e) => problems.push(format!("{name}: {e}.")),
            }
        }
        Answer { found: in_order(candidates, query), problems }
    }

    fn imdb(&self, query: &Query, web: &Agent) -> Result<String> {
        let kind = if query.is_series() { "series" } else { "movie" };
        let url = format!("{}/catalog/{kind}/top/search={}.json", self.titles, escaped(&query.title));
        let titles: Titles = get(web, &url, &[], "")?;
        // Of equals, the first: they come by how well known they are.
        let known = titles.metas.into_iter().filter(|t| imdb_number(&t.id).is_some()).rev();
        let best = known.filter_map(|t| Some((fit(&t, query)?, t.id))).max_by_key(|(points, _)| *points);
        best.map(|(_, id)| id).ok_or_else(|| format!("δεν βρέθηκε ο τίτλος «{}»", query.title))
    }

    fn open(&self, query: &Query, web: &Agent) -> Result<Vec<Candidate>> {
        let imdb = query.imdb.as_deref().unwrap_or("");
        let what = match (query.season, query.episode) {
            (Some(s), Some(e)) => format!("series/{imdb}:{s}:{e}"),
            (None, None) => format!("movie/{imdb}"),
            _ => return Err("γράψε και το επεισόδιο, π.χ. S01E02".into()),
        };
        let list: OpenList = get(web, &format!("{}/subtitles/{what}.json", self.open), &[], "")?;
        let candidate = |s: Open| {
            let file = names::stem(s.subtitle_file_name.as_deref().unwrap_or("").trim()).to_string();
            let mut release = s.movie_release_name.unwrap_or_default().trim().to_string();
            if let Some(group) = s.release_group.filter(|g| !release.to_lowercase().ends_with(&g.to_lowercase())) {
                release = format!("{release}-{group}");
            }
            let id = s.id.as_str().map_or_else(|| s.id.to_string(), String::from);
            Candidate {
                found: found(OPEN, &format!("open-{id}"), &file, &release, &s.lang, s.url),
                release,
                fps: s.fps_milli.unwrap_or(0),
            }
        };
        Ok(list.subtitles.into_iter().filter(|s| !s.url.is_empty()).map(candidate).collect())
    }

    /// https://opensubtitles.stoplight.io
    fn com(&self, query: &Query, key: &str, web: &Agent) -> Result<Vec<Candidate>> {
        let mut languages = query.languages.clone();
        languages.sort();
        let mut ask = vec![
            ("ai_translated", "exclude".into()),
            ("foreign_parts_only", "exclude".into()),
            ("languages", languages.join(",").to_lowercase()),
        ];
        match query.imdb.as_deref().and_then(imdb_number) {
            Some(id) if query.is_series() => ask.push(("parent_imdb_id", id.to_string())),
            Some(id) => ask.push(("imdb_id", id.to_string())),
            None => {
                ask.push(("query", query.title.to_lowercase()));
                ask.extend(query.year.filter(|_| !query.is_series()).map(|y| ("year", y.to_string())));
            }
        }
        ask.extend(query.season.map(|s| ("season_number", s.to_string())));
        ask.extend(query.episode.map(|e| ("episode_number", e.to_string())));
        // In any other order it only answers with where to look instead.
        ask.sort();
        let list: ComList = get(web, &format!("{}/subtitles", self.opensubtitles), &ask, key)?;
        let candidate = |e: ComEntry| {
            // Films on two discs have two files, and are of no use here.
            let [file] = <[ComFile; 1]>::try_from(e.attributes.files).ok()?;
            let release = e.attributes.release.unwrap_or_default();
            let name = file.file_name.unwrap_or_default();
            let (id, language) = (file.file_id.to_string(), e.attributes.language.unwrap_or_default());
            Some(Candidate {
                found: found(OPEN_COM, &format!("com-{id}"), names::stem(&name), &release, &language, id.clone()),
                release,
                fps: (e.attributes.fps.unwrap_or(0.0) * 1000.0) as u64,
            })
        };
        Ok(list.data.into_iter().filter_map(candidate).collect())
    }

    /// https://subdl.com/api-doc
    fn subdl(&self, query: &Query, key: &str, web: &Agent) -> Result<Vec<Candidate>> {
        let mut ask = vec![
            ("api_key", key.to_string()),
            ("type", if query.is_series() { "tv" } else { "movie" }.into()),
            ("languages", query.languages.join(",").to_uppercase()),
            ("subs_per_page", "30".into()),
        ];
        match &query.imdb {
            Some(id) => ask.push(("imdb_id", id.clone())),
            None => {
                // It refuses titles with these.
                ask.push(("film_name", query.title.replace(['<', '>', '{', '}', '[', ']', '\'', '"', '`', '’', ';', '\\', '/'], " ")));
                ask.extend(query.year.filter(|_| !query.is_series()).map(|y| ("year", y.to_string())));
            }
        }
        ask.extend(query.season.map(|s| ("season_number", s.to_string())));
        ask.extend(query.episode.map(|e| ("episode_number", e.to_string())));
        let list: SubdlList = get(web, &format!("{}/subtitles", self.subdl), &ask, "")?;
        let candidate = |s: Subdl| {
            // The rest of the address may be the user's key.
            let path = s.url.split(['?', '#']).next()?.trim_start_matches(&self.subdl_files).trim_start_matches('/').to_string();
            let other = |e: i32| s.episode_from.zip(s.episode_end).is_some_and(|(from, to)| from > 0 && to >= from && !(from..=to).contains(&e));
            if path.is_empty() || path.contains("://") || query.episode.is_some_and(other) {
                return None;
            }
            let release = s.release_name.unwrap_or_default();
            let language = s.language.or(s.lang).unwrap_or_default();
            let address = match (query.season, query.episode) {
                (Some(season), Some(episode)) => format!("{path}#{season}x{episode}"),
                _ => path.clone(),
            };
            let name = s.name.as_deref().map_or("", names::stem);
            Some(Candidate { found: found(SUBDL, &format!("subdl-{path}"), &release, name, &language, address), release, fps: 0 })
        };
        Ok(list.subtitles.into_iter().filter_map(candidate).collect())
    }

    /// The file as the site has it, and which episode is wanted when it is a pack.
    pub(crate) fn fetch(&self, found: &Found, keys: &Keys) -> Result<(Vec<u8>, Option<Code>)> {
        let web = &agent(Some(Duration::from_secs(30)));
        let told = |e: String| format!("{}: {}.", found.provider, e.trim_end_matches('.'));
        let (address, episode) = match found.address.split_once('#') {
            Some((address, code)) => (address, code.split_once('x').and_then(|(s, e)| Some((s.parse().ok()?, e.parse().ok()?)))),
            None => (found.address.as_str(), None),
        };
        let bytes = match found.provider.as_str() {
            OPEN_COM => self.com_link(address, keys.opensubtitles.trim(), web).and_then(|link| bytes(web, &link, &[])),
            SUBDL => bytes(web, &format!("{}/{address}", self.subdl_files), &[("api_key", keys.subdl.trim().to_string())]),
            _ => bytes(web, address, &[]),
        };
        Ok((bytes.map_err(told)?, episode))
    }

    fn com_link(&self, file: &str, key: &str, web: &Agent) -> Result<String> {
        let file: u64 = file.parse().map_err(|_| STRANGE)?;
        let request = web.post(format!("{}/download", self.opensubtitles)).header("User-Agent", ME).header("Api-Key", key);
        // As text its length is told in advance; `send_json` sends it in pieces.
        let ask = serde_json::json!({ "file_id": file }).to_string();
        let mut response = request.header("Content-Type", "application/json").send(ask).map_err(failure)?;
        check(response.status().as_u16())?;
        response.body_mut().read_json::<ComLink>().map(|l| l.link).map_err(|_| STRANGE.into())
    }
}

fn imdb_number(id: &str) -> Option<u64> {
    id.strip_prefix("tt")?.parse().ok()
}

/// Shows the first name, unless only the second says which release it is.
fn found(provider: &str, id: &str, name: &str, other: &str, language: &str, address: String) -> Found {
    let other_is_better = name.is_empty() || (!Release::read(name).is_known() && Release::read(other).is_known());
    let name = if other_is_better && !other.is_empty() { other } else { name };
    Found {
        provider: provider.into(),
        id: id.into(),
        name: if name.is_empty() { provider.into() } else { name.into() },
        language: two_letters(language),
        exact: false,
        address,
    }
}

/// Language first, then the same release, then what looks most like it. Everything once.
fn in_order(mut all: Vec<Candidate>, query: &Query) -> Vec<Found> {
    let video = Release::read(&query.file_name);
    let video_key = names::key(names::stem(&query.file_name));
    let language = |f: &Found| query.languages.iter().position(|l| l.eq_ignore_ascii_case(&f.language));
    all.retain(|c| {
        let named = names::parse(&c.found.name);
        let other = |have: Option<i32>, want: Option<i32>| have.zip(want).is_some_and(|(h, w)| h != w);
        let episode = named.season.zip(named.episode).is_some() && (other(named.season, query.season) || other(named.episode, query.episode));
        language(&c.found).is_some() && !episode
    });
    let mut ranked: Vec<_> = all
        .into_iter()
        .map(|mut c| {
            let releases = [Release::read(&c.found.name), Release::read(&c.release)];
            c.found.exact = releases.iter().any(|r| video.same(r)) || (video.is_known() && names::key(&c.found.name) == video_key);
            let likeness = releases.iter().map(|r| video.likeness(r)).max().unwrap_or(0);
            (language(&c.found), !c.found.exact, std::cmp::Reverse(likeness), c)
        })
        .collect();
    ranked.sort_by_key(|(language, other, likeness, _)| (*language, *other, *likeness));
    let (mut seen, mut names, mut found) = (HashSet::new(), HashSet::new(), Vec::new());
    for (language, .., mut c) in ranked {
        let name = (language, names::key(&c.found.name));
        if !seen.insert((name.clone(), c.fps)) || found.iter().filter(|f: &&Found| f.language == c.found.language).count() == MOST_PER_LANGUAGE {
            continue;
        }
        if !names.insert(name) && c.fps > 0 {
            c.found.name = format!("{} · {} fps", c.found.name, c.fps as f64 / 1000.0);
        }
        found.push(c.found);
    }
    found.truncate(MOST);
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_the_title_that_was_meant() {
        let title = |name: &str, years: &str| Title { id: "tt1".into(), name: name.into(), years: Some(years.into()) };
        let points = |name, years, query| fit(&title(name, years), &Query::parse(query));
        assert!(points("The Matrix", "1999", "The.Matrix.1999.mkv") > points("The Matrix Reloaded", "2003", "The.Matrix.mkv"));
        assert_eq!(points("Dune", "2021", "Dune 1984"), None);
        assert!(points("Wonder Woman 1984", "2020", "Wonder Woman 1984") > points("Wonder Woman", "1984", "Wonder Woman 1984"));
        assert_eq!(points("Something Else", "1985", "Wonder Woman 1984"), None);
        assert!(points("Dogtooth", "2009", "Κυνόδοντας (2009)").is_some());
        assert_eq!(points("Something Else", "2001", "Breaking Bad S01E01"), None);
        assert!(points("Doctor Who", "2005–2022", "Doctor.Who.2010.S05E01").is_some());
    }

    #[test]
    fn languages_are_two_letters() {
        assert_eq!(["ell", "EL", "Greek", "eng", "xx"].map(two_letters), ["el", "el", "el", "en", "xx"]);
    }
}
