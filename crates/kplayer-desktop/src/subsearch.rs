//! Subtitles from the internet for what is playing: the card with the results, and the
//! choice that is found again when the same file opens.

use crate::app::Msg;
use crate::{ControlsWindow, FoundSubs, Panel, Player, names, store};
use kplayer_jellyfin::Item;
use kplayer_mpv::Mpv;
use kplayer_subs::{Answer, Found, Query};
use serde::{Deserialize, Serialize};
use slint::{Global, ModelRc, VecModel};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;

/// Best first.
const LANGUAGES: [&str; 2] = ["el", "en"];
/// Files whose subtitles are remembered.
const MOST: usize = 500;

pub enum Event {
    // From the UI.
    Open,
    Search(String),
    Choose(usize),
    /// A file of the user.
    File(String),
    // From workers; the number tells whether the answer is still wanted.
    Answer(u64, Answer),
    Saved(u64, usize, Result<PathBuf, String>),
}

/// The subtitles that were chosen for a file.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Chosen {
    video: String,
    file: String,
    title: String,
    language: String,
}

/// Last chosen first.
#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
struct Memory(Vec<Chosen>);

fn same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

impl Memory {
    fn file() -> Option<PathBuf> {
        Some(store::files_file()?.with_file_name("subtitles.json"))
    }

    fn load() -> Self {
        let text = Self::file().and_then(|f| std::fs::read(f).ok()).unwrap_or_default();
        serde_json::from_slice(&text).unwrap_or_default()
    }

    fn save(&self) {
        let text = serde_json::to_vec_pretty(self).unwrap_or_default();
        if let Some(Err(e)) = Self::file().map(|f| kplayer_translate::save(&f, &text)) {
            eprintln!("subtitles.json not saved: {e}");
        }
    }

    fn note(&mut self, chosen: Chosen) {
        self.0.retain(|c| !same(&c.video, &chosen.video));
        self.0.insert(0, chosen);
        self.0.truncate(MOST);
    }

    fn of(&self, video: &str) -> Option<&Chosen> {
        self.0.iter().find(|c| same(&c.video, video))
    }
}

pub struct SubSearch {
    ui: slint::Weak<ControlsWindow>,
    tx: Sender<Msg>,
    memory: Memory,
    /// For what is playing.
    query: Query,
    /// The file that is playing, when it is on this computer.
    video: Option<String>,
    /// Its earlier choice has not been looked up yet.
    fresh: bool,
    /// Bumped with every video, and with every search.
    videos: u64,
    searches: u64,
    found: Vec<Found>,
    /// The one that is being fetched.
    fetching: Option<usize>,
}

fn languages() -> Vec<String> {
    LANGUAGES.map(String::from).into()
}

/// What to look for, from what a server knows. The year of an episode is not that of its series.
fn query_of(item: &Item) -> Query {
    let episode = item.kind == "Episode";
    let series = item.series_name.clone().filter(|_| episode);
    Query {
        title: series.unwrap_or_else(|| item.title().into()),
        year: item.production_year.filter(|_| !episode),
        season: item.parent_index_number.filter(|_| episode),
        episode: item.index_number.filter(|_| episode),
        languages: languages(),
        ..Default::default()
    }
}

fn query_of_file(path: &str) -> Query {
    let name = Path::new(path).file_name().unwrap_or_default().to_string_lossy().into_owned();
    Query { file_name: name.clone(), languages: languages(), ..Query::parse(&name) }
}

/// What was typed, with what is known about the video. Unchanged words keep everything.
fn typed(text: &str, known: &Query) -> Query {
    if text.trim() == known.label() {
        return known.clone();
    }
    Query { file_name: known.file_name.clone(), languages: known.languages.clone(), ..Query::parse(text.trim()) }
}

fn row(found: &Found, busy: bool) -> FoundSubs {
    let language = names::language(&found.language).unwrap_or(&found.language);
    FoundSubs {
        name: found.name.as_str().into(),
        about: format!("{language} · {}", found.provider).into(),
        exact: found.exact,
        busy,
    }
}

impl SubSearch {
    pub fn new(ui: slint::Weak<ControlsWindow>, tx: Sender<Msg>) -> Self {
        Self {
            ui,
            tx,
            memory: Memory::load(),
            query: Query::default(),
            video: None,
            fresh: false,
            videos: 0,
            searches: 0,
            found: Vec::new(),
            fetching: None,
        }
    }

    fn player(&self, f: impl FnOnce(Player)) {
        if let Some(ui) = self.ui.upgrade() {
            f(Player::get(&ui));
        }
    }

    /// Another video begins.
    fn begin(&mut self, query: Query, video: Option<String>) {
        self.videos += 1;
        self.searches += 1;
        (self.query, self.video, self.fresh) = (query, video, true);
        self.fetching = None;
        self.found.clear();
        self.player(|p| p.set_panel(Panel::None));
    }

    pub fn play_item(&mut self, item: &Item) {
        self.begin(query_of(item), None);
    }

    /// A file of this computer, or an address.
    pub fn play_file(&mut self, path: &str) {
        let file = Path::new(path).is_file();
        self.begin(if file { query_of_file(path) } else { Query { languages: languages(), ..Default::default() } }, file.then(|| path.into()));
    }

    /// The video has opened. What the user chose for it the last time comes back, unless
    /// something newer is on its way.
    pub fn restore(&mut self, mpv: &Mpv, newer: bool) {
        if !std::mem::take(&mut self.fresh) || newer {
            return;
        }
        let chosen = self.video.as_ref().and_then(|v| self.memory.of(v)).filter(|c| Path::new(&c.file).is_file());
        if let Some(chosen) = chosen {
            self.add(mpv, chosen);
        }
    }

    fn add(&self, mpv: &Mpv, chosen: &Chosen) {
        let file = chosen.file.replace('/', "\\");
        if mpv.command(&["sub-add", &file, "select", &chosen.title, &chosen.language]).is_err() {
            self.player(|p| p.set_message(format!("Δεν άνοιξαν οι υπότιτλοι: {file}").into()));
        }
    }

    fn choose(&mut self, mpv: &Mpv, mut chosen: Chosen) {
        self.add(mpv, &chosen);
        if let Some(video) = &self.video {
            chosen.video = video.clone();
            self.memory.note(chosen);
            self.memory.save();
        }
    }

    pub fn handle(&mut self, event: Event, mpv: Option<&Mpv>) {
        match event {
            Event::Open => {
                let title = self.query.label();
                self.player(|p| {
                    p.set_subs_title(title.as_str().into());
                    p.set_panel(Panel::Subs);
                });
                // What was found before is still there.
                if self.found.is_empty() && !title.is_empty() {
                    self.search(&title);
                }
            }
            Event::Search(text) => self.search(&text),
            Event::Answer(n, answer) if n == self.searches => {
                self.found = answer.found;
                let mut notes = answer.problems;
                if self.found.is_empty() {
                    notes.insert(0, "Δεν βρέθηκαν υπότιτλοι. Δοκίμασε με άλλον τίτλο.".into());
                }
                self.show_rows();
                self.player(|p| {
                    p.set_subs_busy(false);
                    p.set_subs_note(notes.join(" · ").into());
                });
            }
            Event::Choose(at) if self.fetching.is_none() => {
                let Some(found) = self.found.get(at).cloned() else { return };
                self.fetching = Some(at);
                self.show_rows();
                let (n, tx) = (self.videos, self.tx.clone());
                std::thread::spawn(move || {
                    let folder = store::data_dir().join("subtitles");
                    let result = kplayer_subs::download(&found, &store::subtitle_keys(), &folder);
                    let _ = tx.send(Msg::Subs(Event::Saved(n, at, result)));
                });
            }
            Event::Saved(n, at, result) if n == self.videos => {
                self.fetching = None;
                self.show_rows();
                match (result, mpv, self.found.get(at).cloned()) {
                    (Ok(file), Some(mpv), Some(found)) => {
                        let file = file.to_string_lossy().into_owned();
                        self.choose(mpv, Chosen { file, title: found.provider, language: found.language, ..Default::default() });
                        self.player(|p| p.set_panel(Panel::None));
                        if let Some(ui) = self.ui.upgrade() {
                            ui.invoke_focus_player();
                        }
                    }
                    (Err(e), ..) => self.player(|p| p.set_subs_note(format!("Δεν κατέβηκαν οι υπότιτλοι: {e}").into())),
                    _ => {}
                }
            }
            Event::File(file) => {
                if let Some(mpv) = mpv {
                    self.choose(mpv, Chosen { file, ..Default::default() });
                }
            }
            _ => {}
        }
    }

    fn search(&mut self, text: &str) {
        // A download belongs to the rows that are there.
        if text.trim().is_empty() || self.fetching.is_some() {
            return;
        }
        self.searches += 1;
        self.found.clear();
        self.show_rows();
        self.player(|p| {
            p.set_subs_busy(true);
            p.set_subs_note("".into());
        });
        let (n, query, tx) = (self.searches, typed(text, &self.query), self.tx.clone());
        std::thread::spawn(move || {
            let answer = kplayer_subs::search(&query, &store::subtitle_keys());
            let _ = tx.send(Msg::Subs(Event::Answer(n, answer)));
        });
    }

    fn show_rows(&self) {
        let rows: Vec<_> = self.found.iter().enumerate().map(|(i, f)| row(f, self.fetching == Some(i))).collect();
        self.player(|p| p.set_found_subs(ModelRc::new(VecModel::from(rows))));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(kind: &str) -> Item {
        Item {
            kind: kind.into(),
            name: Some("Αρχή".into()),
            series_name: Some("Σειρά".into()),
            production_year: Some(2020),
            index_number: Some(2),
            parent_index_number: Some(1),
            ..Default::default()
        }
    }

    #[test]
    fn asks_for_the_series_of_an_episode() {
        let query = query_of(&item("Episode"));
        assert_eq!((query.title.as_str(), query.year, query.season, query.episode), ("Σειρά", None, Some(1), Some(2)));
        assert_eq!(query.label(), "Σειρά S01E02");
        let film = query_of(&item("Movie"));
        assert_eq!((film.label().as_str(), film.season), ("Αρχή (2020)", None));
    }

    #[test]
    fn unchanged_words_keep_what_is_known() {
        let known = Query { imdb: Some("tt1".into()), file_name: "a.mkv".into(), ..query_of(&item("Movie")) };
        assert_eq!(typed(" Αρχή (2020) ", &known), known);
        let other = typed("Τέλος", &known);
        assert_eq!((other.imdb, other.file_name.as_str(), other.languages), (None, "a.mkv", languages()));
    }

    #[test]
    fn remembers_the_last_choice_for_a_file() {
        let chosen = |video: &str, file: &str| Chosen { video: video.into(), file: file.into(), ..Default::default() };
        let mut memory = Memory::default();
        memory.note(chosen(r"D:\Α.mkv", "1.srt"));
        memory.note(chosen(r"D:\Β.mkv", "2.srt"));
        memory.note(chosen(r"d:\α.mkv", "3.srt"));
        assert_eq!(memory.of(r"D:\Α.MKV").map(|c| c.file.as_str()), Some("3.srt"));
        assert_eq!((memory.0.len(), memory.of("x")), (2, None));
    }

    #[test]
    fn results_name_the_language_in_greek() {
        let found = Found { provider: "SubDL".into(), id: "1".into(), name: "A".into(), language: "el".into(), exact: true, address: "".into() };
        assert_eq!(row(&found, false).about, "Ελληνικά · SubDL");
    }
}
