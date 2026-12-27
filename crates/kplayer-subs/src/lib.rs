//! Looks for subtitles on several sites at the same time.

mod file;
mod names;
mod sites;

pub use sites::Sites;

use std::path::{Path, PathBuf};

/// What the subtitles are for. Anything may be missing except the title.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Query {
    /// Of the series, for an episode.
    pub title: String,
    pub year: Option<i32>,
    pub season: Option<i32>,
    pub episode: Option<i32>,
    /// "tt0111161"; of the series, for an episode.
    pub imdb: Option<String>,
    /// Name of the video file, to prefer subtitles of the same release.
    pub file_name: String,
    /// Two letters each, best first: ["el", "en"].
    pub languages: Vec<String>,
}

impl Query {
    /// Reads title, year, season and episode out of a file name or something the user typed.
    pub fn parse(name: &str) -> Self {
        names::parse(name)
    }

    /// For the user: "Breaking Bad S01E02", "The Matrix (1999)".
    pub fn label(&self) -> String {
        let title = &self.title;
        match (self.season, self.episode, self.year) {
            (Some(s), Some(e), _) => format!("{title} S{s:02}E{e:02}"),
            (None, Some(e), _) => format!("{title} E{e:02}"),
            (Some(s), None, _) => format!("{title} S{s:02}"),
            (None, None, Some(year)) => format!("{title} ({year})"),
            _ => title.clone(),
        }
    }

    fn is_series(&self) -> bool {
        self.season.is_some() || self.episode.is_some()
    }
}

/// Keys of the user. A site whose key is empty is not asked; there is always one that needs none.
#[derive(Clone, Default, PartialEq)]
pub struct Keys {
    pub opensubtitles: String,
    pub subdl: String,
}

/// Says which keys there are, never what they are.
impl std::fmt::Debug for Keys {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let there = |key: &str| if key.trim().is_empty() { "-" } else { "***" };
        f.debug_struct("Keys")
            .field("opensubtitles", &there(&self.opensubtitles))
            .field("subdl", &there(&self.subdl))
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    /// Name of the site, for the user.
    pub provider: String,
    /// Tells it from the others of the same answer.
    pub id: String,
    /// Of the release or file.
    pub name: String,
    /// Two letters.
    pub language: String,
    /// The same release as the video.
    pub exact: bool,
    /// What `download` needs.
    pub address: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Answer {
    /// Best first.
    pub found: Vec<Found>,
    /// Sites that did not answer, in words for the user.
    pub problems: Vec<String>,
}

/// Blocks, at most about 20 seconds.
pub fn search(query: &Query, keys: &Keys) -> Answer {
    search_at(&Sites::default(), query, keys)
}

/// Puts the subtitles in `folder` as UTF-8 text and says where. Blocks.
pub fn download(found: &Found, keys: &Keys, folder: &Path) -> Result<PathBuf, String> {
    download_at(&Sites::default(), found, keys, folder)
}

/// `search`, with the sites somewhere else.
pub fn search_at(sites: &Sites, query: &Query, keys: &Keys) -> Answer {
    sites.search(query, keys)
}

/// `download`, with the sites somewhere else.
pub fn download_at(sites: &Sites, found: &Found, keys: &Keys, folder: &Path) -> Result<PathBuf, String> {
    let (bytes, episode) = sites.fetch(found, keys)?;
    let text = file::text(bytes, episode, &found.name, &found.language)?;
    file::save(&text, &found.name, &found.language, folder)
}
