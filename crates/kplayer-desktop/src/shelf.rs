//! The order in which a library is shown, and what of it is left out.

use kplayer_jellyfin::Item;
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub enum Sort {
    /// As the server has it, which knows about articles and accents.
    #[default]
    Name,
    Added,
    Year,
    Rating,
}

impl Sort {
    pub fn title(self) -> &'static str {
        match self {
            Sort::Name => "Κατά όνομα",
            Sort::Added => "Νεότερες προσθήκες",
            Sort::Year => "Κατά έτος",
            Sort::Rating => "Κατά βαθμολογία",
        }
    }
}

/// What the user has chosen for one library.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Shelf {
    pub sort: Sort,
    pub unwatched: bool,
    /// Empty for all.
    pub genre: String,
}

/// The orders that these can be put in.
pub fn sorts(items: &[Item]) -> Vec<Sort> {
    let mut all = vec![Sort::Name];
    if items.iter().any(|i| i.date_created.is_some()) {
        all.push(Sort::Added);
    }
    if items.iter().any(|i| i.production_year.is_some()) {
        all.push(Sort::Year);
    }
    if items.iter().any(|i| i.community_rating.is_some()) {
        all.push(Sort::Rating);
    }
    all
}

pub fn genres(items: &[Item]) -> Vec<String> {
    let all: BTreeSet<_> = items.iter().flat_map(|i| &i.genres).filter(|g| !g.is_empty()).cloned().collect();
    all.into_iter().collect()
}

pub fn arranged(items: &[Item], shelf: &Shelf) -> Vec<Item> {
    // A genre that is no longer there would hide everything.
    let genre = Some(&shelf.genre).filter(|g| items.iter().any(|i| i.genres.contains(g)));
    let wanted = |i: &&Item| !(shelf.unwatched && i.played()) && genre.is_none_or(|g| i.genres.contains(g));
    let mut found: Vec<_> = items.iter().filter(wanted).cloned().collect();
    // Highest first; those that say nothing go last. Equal ones stay in the order of their names.
    match shelf.sort {
        Sort::Name => {}
        Sort::Added => found.sort_by(|a, b| b.date_created.cmp(&a.date_created)),
        Sort::Year => found.sort_by_key(|i| std::cmp::Reverse(i.production_year)),
        Sort::Rating => found.sort_by(|a, b| b.community_rating.partial_cmp(&a.community_rating).unwrap_or(Ordering::Equal)),
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use kplayer_jellyfin::UserData;

    fn item(id: &str, year: Option<i32>, rating: Option<f32>, genre: &str, played: bool) -> Item {
        Item {
            id: id.into(),
            production_year: year,
            community_rating: rating,
            genres: vec![genre.into()],
            user_data: Some(UserData { played, ..Default::default() }),
            ..Default::default()
        }
    }

    #[test]
    fn sorts_and_leaves_out() {
        let all = [item("a", None, Some(7.0), "Δράμα", true), item("b", Some(1999), None, "Κωμωδία", false), item("c", Some(2020), Some(8.5), "Δράμα", false)];
        let ids = |shelf: Shelf| arranged(&all, &shelf).into_iter().map(|i| i.id).collect::<String>();
        assert_eq!(ids(Shelf::default()), "abc");
        assert_eq!(ids(Shelf { sort: Sort::Year, ..Default::default() }), "cba");
        assert_eq!(ids(Shelf { sort: Sort::Rating, ..Default::default() }), "cab");
        assert_eq!(ids(Shelf { unwatched: true, ..Default::default() }), "bc");
        assert_eq!(ids(Shelf { genre: "Δράμα".into(), unwatched: true, ..Default::default() }), "c");
        assert_eq!(ids(Shelf { genre: "Γουέστερν".into(), ..Default::default() }), "abc");
        assert_eq!(sorts(&all), [Sort::Name, Sort::Year, Sort::Rating]);
        assert_eq!(genres(&all), ["Δράμα", "Κωμωδία"]);
    }
}
