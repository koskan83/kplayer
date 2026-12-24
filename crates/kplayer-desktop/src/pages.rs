//! What each library page contains. Runs on worker threads; knows nothing about the UI.

use kplayer_jellyfin::{Client, Item, Result};

#[derive(Debug, Clone, PartialEq)]
pub enum Place {
    Home,
    Folder(Item),
    /// A movie or series page.
    Title(Item),
    Search(String),
    /// The site of YouTube.
    Web,
}

impl Place {
    pub fn title(&self) -> String {
        match self {
            Place::Home => String::new(),
            Place::Folder(item) | Place::Title(item) => item.title().to_string(),
            Place::Search(term) => format!("Αναζήτηση: {term}"),
            Place::Web => "YouTube".into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Layout {
    Posters,
    Wide,
    /// Posters wrapped over as many lines as needed.
    Grid,
    /// Landscape pictures from many places.
    Stills,
}

impl Layout {
    pub fn is_wide(self) -> bool {
        !matches!(self, Layout::Posters | Layout::Grid)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Section {
    pub title: String,
    pub layout: Layout,
    pub items: Vec<Item>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Play {
    pub item: Item,
    pub text: String,
}

/// The block at the top of a page.
#[derive(Debug, Clone, PartialEq)]
pub enum Top {
    /// A movie or series.
    Title(Item, Option<Play>),
    /// What the home page suggests, with the reason, and the item whose page tells more.
    Hero { item: Item, play: Play, why: &'static str, more: Option<Item> },
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Page {
    pub top: Option<Top>,
    pub sections: Vec<Section>,
    /// The libraries, when the page had to look them up.
    pub views: Option<Vec<Item>>,
}

pub fn clock(seconds: f64) -> String {
    let s = seconds.max(0.0) as u64;
    match s / 3600 {
        0 => format!("{}:{:02}", s / 60, s % 60),
        h => format!("{h}:{:02}:{:02}", s / 60 % 60, s % 60),
    }
}

/// "απομένουν 23 λεπτά", for something that was begun.
pub fn remaining(item: &Item) -> Option<String> {
    let left = item.duration() - item.resume_position();
    if item.resume_position() <= 0.0 || left <= 0.0 {
        return None;
    }
    Some(match (left / 60.0).ceil() as u64 {
        1 => "απομένει 1 λεπτό".into(),
        m if m < 60 => format!("απομένουν {m} λεπτά"),
        m => format!("απομένουν {} ώ. {} λ.", m / 60, m % 60),
    })
}

fn play(item: Item) -> Play {
    let what = item.episode_code().map(|c| format!(" {c}")).unwrap_or_default();
    let text = match item.resume_position() {
        p if p > 0.0 => format!("Συνέχεια{what} από {}", clock(p)),
        _ => format!("Αναπαραγωγή{what}"),
    };
    Play { item, text }
}

/// The episode to offer: one already started, else the first unwatched, else the first.
fn next_episode(episodes: &[Item]) -> Option<&Item> {
    episodes
        .iter()
        .find(|e| e.resume_position() > 0.0)
        .or_else(|| episodes.iter().find(|e| !e.played()))
        .or(episodes.first())
}

fn seasons(episodes: Vec<Item>) -> Vec<Section> {
    let mut sections: Vec<(Option<i32>, Section)> = Vec::new();
    for episode in episodes {
        let number = episode.parent_index_number;
        match sections.last_mut() {
            Some((n, section)) if *n == number => section.items.push(episode),
            _ => {
                let title = episode.season_name.clone().unwrap_or_else(|| "Επεισόδια".into());
                sections.push((number, Section { title, layout: Layout::Wide, items: vec![episode] }));
            }
        }
    }
    sections.into_iter().map(|(_, s)| s).collect()
}

fn is_supported(view: &Item) -> bool {
    matches!(
        view.collection_type.as_deref(),
        None | Some("movies" | "tvshows" | "homevideos" | "boxsets" | "musicvideos" | "folders" | "unknown")
    )
}

fn section(title: &str, layout: Layout, items: Vec<Item>) -> Section {
    Section { title: title.into(), layout, items }
}

/// The page that tells more about something on the home page.
fn more(item: &Item) -> Option<Item> {
    match item.kind.as_str() {
        "Movie" | "Series" => Some(item.clone()),
        "Episode" => {
            let (id, name) = (item.series_id.clone()?, item.series_name.clone());
            Some(Item { id, name, kind: "Series".into(), ..Default::default() })
        }
        _ => None,
    }
}

fn hero(item: Item, why: &'static str) -> Top {
    Top::Hero { more: more(&item), play: play(item.clone()), item, why }
}

fn jellyfin_home(client: &Client) -> Result<Page> {
    let views: Vec<_> = client.views()?.into_iter().filter(is_supported).collect();
    let (resume, next_up, latest) = std::thread::scope(|s| {
        let resume = s.spawn(|| client.resume());
        let next_up = s.spawn(|| client.next_up());
        let latest: Vec<_> = views.iter().map(|v| s.spawn(|| client.latest(&v.id))).collect();
        (resume.join().unwrap(), next_up.join().unwrap(), latest.into_iter().map(|h| h.join().unwrap()).collect::<Vec<_>>())
    });
    let (resume, next_up) = (resume?, next_up?);
    // A library that cannot list its latest items should not hide the others.
    let latest: Vec<_> = latest.into_iter().map(|l| l.unwrap_or_default()).collect();
    let new = latest.iter().flatten().find(|i| i.is_playable());
    let first = [(resume.first(), "Συνέχισε να βλέπεις"), (next_up.first(), "Επόμενο επεισόδιο"), (new, "Νέο στη βιβλιοθήκη")];
    let top = first.into_iter().find_map(|(item, why)| Some((item?, why))).map(|(item, why)| {
        // Lists leave the description out.
        hero(client.item(&item.id).unwrap_or_else(|_| item.clone()), why)
    });
    let mut sections = vec![
        section("Συνέχισε να βλέπεις", Layout::Stills, resume),
        section("Επόμενα επεισόδια", Layout::Stills, next_up),
    ];
    for (view, items) in views.iter().zip(latest) {
        sections.push(section(&format!("Νέα: {}", view.title()), Layout::Posters, items));
    }
    Ok(filled(Page { top, sections, views: Some(views) }))
}

fn filled(mut page: Page) -> Page {
    page.sections.retain(|s| !s.items.is_empty());
    page
}

pub fn fetch(client: Option<&Client>, place: &Place) -> Result<Page> {
    let Some(client) = client else { return Ok(Page::default()) };
    match place {
        Place::Title(item) if item.kind == "Series" => {
            let series = client.item(&item.id)?;
            let episodes = client.episodes(&item.id)?;
            let next = next_episode(&episodes).cloned().map(play);
            Ok(Page { top: Some(Top::Title(series, next)), sections: seasons(episodes), ..Default::default() })
        }
        Place::Title(item) => {
            let item = client.item(&item.id)?;
            Ok(Page { top: Some(Top::Title(item.clone(), Some(play(item)))), ..Default::default() })
        }
        Place::Folder(parent) => {
            Ok(filled(Page { sections: vec![section("", Layout::Grid, client.children(parent)?)], ..Default::default() }))
        }
        Place::Home => jellyfin_home(client),
        Place::Search(term) => {
            Ok(filled(Page { sections: vec![section("", Layout::Grid, client.search(term)?)], ..Default::default() }))
        }
        Place::Web => Ok(Page::default()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kplayer_jellyfin::UserData;

    fn episode(season: i32, n: i32, played: bool, ticks: i64) -> Item {
        Item {
            id: format!("{season}-{n}"),
            kind: "Episode".into(),
            parent_index_number: Some(season),
            index_number: Some(n),
            user_data: Some(UserData { played, playback_position_ticks: ticks }),
            ..Default::default()
        }
    }

    #[test]
    fn formats_time() {
        assert_eq!(clock(0.0), "0:00");
        assert_eq!(clock(65.9), "1:05");
        assert_eq!(clock(3725.0), "1:02:05");
        assert_eq!(clock(-3.0), "0:00");
    }

    #[test]
    fn offers_the_right_episode() {
        let list = [episode(1, 1, true, 0), episode(1, 2, false, 0), episode(1, 3, false, 650_000_000)];
        assert_eq!(play(next_episode(&list).unwrap().clone()).text, "Συνέχεια S01E03 από 1:05");
        assert_eq!(next_episode(&list[..2]).unwrap().id, "1-2");
        assert_eq!(next_episode(&list[..1]).unwrap().id, "1-1");
        assert!(next_episode(&[]).is_none());
    }

    #[test]
    fn says_how_much_is_left() {
        let item = |at: i64, of: i64| Item {
            run_time_ticks: Some(of * 10_000_000),
            user_data: Some(UserData { played: false, playback_position_ticks: at * 10_000_000 }),
            ..Default::default()
        };
        assert_eq!(remaining(&item(60, 1500)).as_deref(), Some("απομένουν 24 λεπτά"));
        assert_eq!(remaining(&item(1470, 1500)).as_deref(), Some("απομένει 1 λεπτό"));
        assert_eq!(remaining(&item(600, 7800)).as_deref(), Some("απομένουν 2 ώ. 0 λ."));
        assert_eq!(remaining(&item(0, 1500)), None);
    }

    #[test]
    fn groups_seasons() {
        let s = seasons(vec![episode(1, 1, false, 0), episode(1, 2, false, 0), episode(2, 1, false, 0)]);
        assert_eq!(s.iter().map(|s| s.items.len()).collect::<Vec<_>>(), [2, 1]);
    }
}
