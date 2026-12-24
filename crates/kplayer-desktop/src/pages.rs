//! What each library page contains. Runs on worker threads; knows nothing about the UI.

use crate::sources::{Client, Sources};
use crate::web::Site;
use kplayer_jellyfin::{Error, Item};

#[derive(Debug, Clone, PartialEq)]
pub enum Place {
    Home,
    Folder(Item),
    /// A movie or series page.
    Title(Item),
    Search(String),
    /// A site shown as it is.
    Web(Site),
}

impl Place {
    pub fn title(&self) -> String {
        match self {
            Place::Home => String::new(),
            Place::Folder(item) | Place::Title(item) => item.title().to_string(),
            Place::Search(term) => format!("Αναζήτηση: {term}"),
            Place::Web(site) => site.title().into(),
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
    /// What could not be shown, when there is something else to show.
    pub problem: Option<String>,
}

/// Why there is no page, and whether it was Jellyfin that said so.
#[derive(Debug, Clone, PartialEq)]
pub struct Failure {
    pub jellyfin: bool,
    pub error: Error,
}

type Result<T> = std::result::Result<T, Failure>;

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

/// Asks all servers at the same time. One that fails does not hide the others.
fn ask_all<T: Send>(
    clients: &[Client],
    ask: impl Fn(&Client) -> kplayer_jellyfin::Result<T> + Sync,
) -> Result<(Vec<(&Client, T)>, Option<String>)> {
    let ask = &ask;
    let answers: Vec<_> = std::thread::scope(|s| {
        let all: Vec<_> = clients.iter().map(|c| s.spawn(move || ask(c))).collect();
        all.into_iter().map(|h| h.join().unwrap()).collect()
    });
    gather(clients.iter().zip(answers).map(|(c, a)| (c, c.is_jellyfin(), a)).collect(), Client::label)
}

type Gathered<'a, C, T> = (Vec<(&'a C, T)>, Option<String>);

fn gather<'a, C, T>(
    answers: Vec<(&'a C, bool, kplayer_jellyfin::Result<T>)>,
    label: impl Fn(&C) -> String,
) -> Result<Gathered<'a, C, T>> {
    let (mut good, mut problems, mut failures) = (Vec::new(), Vec::new(), Vec::new());
    for (client, jellyfin, answer) in answers {
        match answer {
            Ok(answer) => good.push((client, answer)),
            // The user has to sign in again.
            Err(error @ Error::Unauthorized) if jellyfin => return Err(Failure { jellyfin, error }),
            Err(error) => {
                problems.push(format!("{}: {error}", label(client)));
                failures.push(Failure { jellyfin, error });
            }
        }
    }
    match failures.into_iter().next() {
        Some(failure) if good.is_empty() => Err(failure),
        _ => Ok((good, (!problems.is_empty()).then(|| problems.join(" · ")))),
    }
}

/// One from each list in turn, as none of them says when something was last watched.
fn in_turn(lists: Vec<Vec<Item>>) -> Vec<Item> {
    let mut lists: Vec<_> = lists.into_iter().map(Vec::into_iter).collect();
    let mut all = Vec::new();
    loop {
        let before = all.len();
        all.extend(lists.iter_mut().filter_map(Iterator::next));
        if all.len() == before {
            return all;
        }
    }
}

/// What one server has for the home page.
struct Part {
    views: Vec<Item>,
    resume: Vec<Item>,
    next_up: Vec<Item>,
    latest: Vec<Vec<Item>>,
}

fn part(client: &Client) -> kplayer_jellyfin::Result<Part> {
    let views: Vec<_> = client.views()?.into_iter().filter(is_supported).collect();
    let (resume, next_up, latest) = std::thread::scope(|s| {
        let resume = s.spawn(|| client.resume());
        let next_up = s.spawn(|| client.next_up());
        let latest: Vec<_> = views.iter().map(|v| s.spawn(|| client.latest(v))).collect();
        (resume.join().unwrap(), next_up.join().unwrap(), latest.into_iter().map(|h| h.join().unwrap()).collect::<Vec<_>>())
    });
    // A library that cannot list its latest items should not hide the others.
    let latest = latest.into_iter().map(|l| l.unwrap_or_default()).collect();
    Ok(Part { views, resume: resume?, next_up: next_up?, latest })
}

fn home(sources: &Sources) -> Result<Page> {
    let clients = sources.all();
    let (parts, problem) = ask_all(&clients, part)?;
    let (mut views, mut resume, mut next_up, mut news) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let several = clients.len() > 1;
    for (client, part) in parts {
        for (view, items) in part.views.iter().zip(part.latest) {
            let from = if several { format!(" ({})", client.label()) } else { String::new() };
            news.push(section(&format!("Νέα: {}{from}", view.title()), Layout::Posters, items));
        }
        views.extend(part.views);
        resume.push(part.resume);
        next_up.push(part.next_up);
    }
    let (resume, next_up) = (in_turn(resume), in_turn(next_up));
    let new = news.iter().flat_map(|s| &s.items).find(|i| i.is_playable());
    let first = [(resume.first(), "Συνέχισε να βλέπεις"), (next_up.first(), "Επόμενο επεισόδιο"), (new, "Νέο στη βιβλιοθήκη")];
    let top = first.into_iter().find_map(|(item, why)| Some((item?, why))).map(|(item, why)| {
        // Lists leave the description out.
        let full = sources.of(&item.id).and_then(|c| c.item(&item.id).ok());
        hero(full.unwrap_or_else(|| item.clone()), why)
    });
    let mut sections = vec![
        section("Συνέχισε να βλέπεις", Layout::Stills, resume),
        section("Επόμενα επεισόδια", Layout::Stills, next_up),
    ];
    sections.extend(news);
    Ok(filled(Page { top, sections, views: Some(views), problem }))
}

fn search(sources: &Sources, term: &str) -> Result<Page> {
    let clients = sources.all();
    let (found, problem) = ask_all(&clients, |c| c.search(term))?;
    let title = |c: &Client| if clients.len() > 1 { c.label() } else { String::new() };
    let sections = found.into_iter().map(|(c, items)| section(&title(c), Layout::Grid, items)).collect();
    Ok(filled(Page { sections, problem, ..Default::default() }))
}

fn filled(mut page: Page) -> Page {
    page.sections.retain(|s| !s.items.is_empty());
    page
}

/// A page about one thing, from the server that has it.
fn single(client: &Client, place: &Place) -> kplayer_jellyfin::Result<Page> {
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
        Place::Home | Place::Search(_) | Place::Web(_) => Ok(Page::default()),
    }
}

pub fn fetch(sources: &Sources, place: &Place) -> Result<Page> {
    match place {
        Place::Title(item) | Place::Folder(item) => {
            let gone = || Failure { jellyfin: false, error: Error::Network("ο server δεν είναι συνδεδεμένος".into()) };
            let client = sources.of(&item.id).ok_or_else(gone)?;
            single(&client, place).map_err(|error| Failure { jellyfin: client.is_jellyfin(), error })
        }
        Place::Home => home(sources),
        Place::Search(term) => search(sources, term),
        Place::Web(_) => Ok(Page::default()),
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
    fn one_server_down_does_not_hide_the_other() {
        let label = |name: &&str| name.to_string();
        let down = || Err::<i32, _>(Error::Status(500));
        let (good, problem) = gather(vec![(&"Jellyfin", true, Ok(1)), (&"Plex", false, down())], label).unwrap();
        assert_eq!((good, problem.as_deref()), (vec![(&"Jellyfin", 1)], Some("Plex: ο server απάντησε με σφάλμα 500")));
        let both = gather(vec![(&"Jellyfin", true, down()), (&"Plex", false, down())], label);
        assert_eq!(both, Err(Failure { jellyfin: true, error: Error::Status(500) }));
        // Only Jellyfin's sign-in can end this way.
        let out = |jellyfin: bool| gather(vec![(&"a", !jellyfin, Ok(1)), (&"b", jellyfin, Err(Error::Unauthorized))], label);
        assert!(out(true).is_err() && out(false).is_ok());
        assert_eq!(gather::<&str, i32>(vec![], label), Ok((vec![], None)));
    }

    #[test]
    fn takes_from_servers_in_turn() {
        let lists = vec![vec![episode(1, 1, false, 0), episode(1, 2, false, 0), episode(1, 3, false, 0)], vec![episode(2, 1, false, 0)]];
        let ids: Vec<_> = in_turn(lists).into_iter().map(|i| i.id).collect();
        assert_eq!(ids, ["1-1", "2-1", "1-2", "1-3"]);
    }

    #[test]
    fn groups_seasons() {
        let s = seasons(vec![episode(1, 1, false, 0), episode(1, 2, false, 0), episode(2, 1, false, 0)]);
        assert_eq!(s.iter().map(|s| s.items.len()).collect::<Vec<_>>(), [2, 1]);
    }
}
