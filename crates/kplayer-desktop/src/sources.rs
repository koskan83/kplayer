//! The servers that are signed in to. The id of an item tells which of them it is from.

use crate::{files, folders};
use kplayer_jellyfin::{self as jellyfin, Error, ImageRef, Item, Report, Result, Stream, Trickplay};
use kplayer_plex::{self as plex, RemoteFile};
use std::collections::BTreeSet;

#[derive(Clone)]
pub enum Client {
    Jellyfin(jellyfin::Client),
    Plex(plex::Client),
}

/// The same call to whichever server it is.
macro_rules! either {
    ($client:expr, $c:ident => $call:expr) => {
        match $client {
            Client::Jellyfin($c) => $call,
            Client::Plex($c) => $call,
        }
    };
}

impl Client {
    pub fn is_jellyfin(&self) -> bool {
        matches!(self, Client::Jellyfin(_))
    }

    pub fn views(&self) -> Result<Vec<Item>> {
        either!(self, c => c.views())
    }

    /// `hidden`: libraries of this server to leave out, here and below.
    pub fn resume(&self, hidden: &[String]) -> Result<Vec<Item>> {
        either!(self, c => c.resume(hidden))
    }

    pub fn next_up(&self, hidden: &[String]) -> Result<Vec<Item>> {
        either!(self, c => c.next_up(hidden))
    }

    pub fn latest(&self, view: &Item) -> Result<Vec<Item>> {
        match self {
            Client::Jellyfin(c) => c.latest(&view.id),
            Client::Plex(c) => c.latest(view),
        }
    }

    pub fn children(&self, parent: &Item) -> Result<Vec<Item>> {
        either!(self, c => c.children(parent))
    }

    pub fn search(&self, term: &str, hidden: &[String]) -> Result<Vec<Item>> {
        either!(self, c => c.search(term, hidden))
    }

    pub fn item(&self, id: &str) -> Result<Item> {
        either!(self, c => c.item(id))
    }

    pub fn episodes(&self, series: &str) -> Result<Vec<Item>> {
        either!(self, c => c.episodes(series))
    }

    pub fn next_episode(&self, item: &Item) -> Result<Option<Item>> {
        either!(self, c => c.next_episode(item))
    }

    pub fn previews(&self, id: &str, source: &str) -> Result<Option<Trickplay>> {
        match self {
            Client::Jellyfin(c) => Ok(c.item(id)?.trickplay_for(source)),
            Client::Plex(c) => c.previews(id, source),
        }
    }

    pub fn preview_sheet(&self, info: &Trickplay, sheet: u32) -> Result<Vec<u8>> {
        match self {
            Client::Jellyfin(c) => c.trickplay_sheet(info, sheet),
            Client::Plex(c) => c.preview(info, sheet),
        }
    }

    pub fn image(&self, image: &ImageRef, width: u32) -> Result<Vec<u8>> {
        either!(self, c => c.image(image, width))
    }

    pub fn subtitle(&self, url: &str) -> Result<Vec<u8>> {
        either!(self, c => c.subtitle(url))
    }

    /// The video itself, where the server cannot take the subtitles out of it.
    pub fn open(&self, url: &str) -> Result<RemoteFile> {
        match self {
            Client::Jellyfin(_) => Err(Error::Status(404)),
            Client::Plex(c) => c.open(url),
        }
    }

    pub fn media_header(&self) -> String {
        either!(self, c => c.media_header())
    }

    pub fn stream(&self, id: &str) -> Result<Stream> {
        either!(self, c => c.stream(id))
    }

    pub fn report(&self, stream: &Stream, report: Report, seconds: f64, paused: bool) -> Result<()> {
        either!(self, c => c.report(stream, report, seconds, paused))
    }

    /// What the server is called where there is more than one.
    pub fn label(&self) -> String {
        match self {
            Client::Jellyfin(_) => "Jellyfin".into(),
            Client::Plex(c) if c.name.is_empty() => "Plex".into(),
            Client::Plex(c) => format!("Plex · {}", c.name),
        }
    }
}

#[derive(Clone, Default)]
pub struct Sources {
    pub jellyfin: Option<jellyfin::Client>,
    pub plex: Vec<plex::Client>,
    /// Libraries that the user does not want to see.
    pub hidden: BTreeSet<String>,
    /// Folders that the user has added.
    pub folders: Vec<String>,
    /// Videos of this computer that were begun, for the home page.
    pub begun: Vec<Item>,
}

impl Sources {
    pub fn all(&self) -> Vec<Client> {
        let plex = self.plex.iter().cloned().map(Client::Plex);
        self.jellyfin.iter().cloned().map(Client::Jellyfin).chain(plex).collect()
    }

    pub fn is_empty(&self) -> bool {
        self.jellyfin.is_none() && self.plex.is_empty()
    }

    /// The server that something is from.
    pub fn of(&self, id: &str) -> Option<Client> {
        if folders::path_of(id).is_some() || id.starts_with(files::ID) {
            return None;
        }
        if id.starts_with(plex::ID) {
            return self.plex.iter().find(|c| c.owns(id)).cloned().map(Client::Plex);
        }
        self.jellyfin.clone().map(Client::Jellyfin)
    }
}
