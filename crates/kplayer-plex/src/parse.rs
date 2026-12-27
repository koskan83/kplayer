//! Turns the answers of a server into items. Plex writes some numbers as text and leaves out
//! whatever is empty, so fields are looked up one by one.

use crate::ID;
use kplayer_jellyfin::{Item, UserData};
use serde_json::Value;
use std::collections::HashMap;

/// Marks the id of a library, apart from the number of an item.
pub const SECTION: &str = "section-";
const TICKS_PER_MS: i64 = 10_000;

pub fn text(v: &Value, field: &str) -> Option<String> {
    match &v[field] {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

pub fn number(v: &Value, field: &str) -> Option<i64> {
    match &v[field] {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
        Value::String(s) => s.parse().ok(),
        _ => None,
    }
}

fn decimal(v: &Value, field: &str) -> Option<f32> {
    v[field].as_f64().or_else(|| v[field].as_str()?.parse().ok()).map(|n| n as f32)
}

pub fn flag(v: &Value, field: &str) -> bool {
    v[field].as_bool().unwrap_or_else(|| number(v, field) == Some(1))
}

pub fn list<'a>(v: &'a Value, field: &str) -> &'a [Value] {
    v[field].as_array().map_or(&[], Vec::as_slice)
}

fn poster(path: Option<String>) -> Option<HashMap<String, String>> {
    path.map(|p| HashMap::from([("Primary".to_string(), p)]))
}

fn section_id(machine: &str, key: &str) -> String {
    format!("{ID}{machine}:{SECTION}{key}")
}

/// A library, if it has videos.
pub fn section(machine: &str, v: &Value) -> Option<Item> {
    let kind = match text(v, "type")?.as_str() {
        "movie" => "movies",
        "show" => "tvshows",
        _ => return None,
    };
    Some(Item {
        id: section_id(machine, &text(v, "key")?),
        name: text(v, "title"),
        kind: "CollectionFolder".into(),
        collection_type: Some(kind.into()),
        ..Default::default()
    })
}

pub fn item(machine: &str, v: &Value) -> Option<Item> {
    let kind = match text(v, "type")?.as_str() {
        "movie" => "Movie",
        "show" => "Series",
        "season" => "Season",
        "episode" => "Episode",
        "clip" => "Video",
        "collection" => "BoxSet",
        _ => return None,
    };
    let id = |field| text(v, field).map(|key| format!("{ID}{machine}:{key}"));
    let small = |field| number(v, field).and_then(|n| i32::try_from(n).ok());
    let is_episode = kind == "Episode";
    let leaves = number(v, "leafCount").unwrap_or(0);
    let played = match kind {
        "Series" | "Season" => leaves > 0 && number(v, "viewedLeafCount").unwrap_or(0) >= leaves,
        _ => number(v, "viewCount").unwrap_or(0) > 0,
    };
    Some(Item {
        id: id("ratingKey")?,
        name: text(v, "title"),
        kind: kind.into(),
        overview: text(v, "summary"),
        production_year: small("year"),
        run_time_ticks: number(v, "duration").map(|ms| ms * TICKS_PER_MS),
        // All of the same length, so that they compare as text.
        date_created: number(v, "addedAt").map(|s| format!("{s:012}")),
        community_rating: decimal(v, "audienceRating").or_else(|| decimal(v, "rating")),
        genres: list(v, "Genre").iter().filter_map(|g| text(g, "tag")).collect(),
        index_number: small("index"),
        parent_index_number: small("parentIndex"),
        series_name: text(v, "grandparentTitle").filter(|_| is_episode),
        series_id: id("grandparentRatingKey").filter(|_| is_episode),
        season_name: text(v, "parentTitle").filter(|_| is_episode),
        image_tags: poster(text(v, "thumb")),
        series_primary_image_tag: text(v, "grandparentThumb").filter(|_| is_episode),
        backdrop_image_tags: text(v, "art").into_iter().collect(),
        user_data: Some(UserData { playback_position_ticks: number(v, "viewOffset").unwrap_or(0) * TICKS_PER_MS, played }),
        library: text(v, "librarySectionID").map(|key| section_id(machine, &key)),
        ..Default::default()
    })
}

/// The series of an episode, as far as the episode describes it.
pub fn series_of(episode: &Item) -> Option<Item> {
    Some(Item {
        id: episode.series_id.clone()?,
        name: episode.series_name.clone(),
        kind: "Series".into(),
        image_tags: poster(episode.series_primary_image_tag.clone()),
        backdrop_image_tags: episode.backdrop_image_tags.clone(),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_an_episode() {
        let e = item(
            "abc",
            &json!({ "type": "episode", "ratingKey": "12", "title": "Τίτλος", "index": 2, "parentIndex": 1, "duration": 100_000,
                "viewOffset": 25_000, "grandparentRatingKey": "10", "grandparentTitle": "Σειρά",
                "thumb": "/t", "grandparentThumb": "/g", "art": "/a", "year": "2020",
                "addedAt": 1_700_000_000, "rating": "7.5", "Genre": [{ "tag": "Δράμα" }] }),
        )
        .unwrap();
        assert_eq!((e.id.as_str(), e.series_id.as_deref()), ("plex:abc:12", Some("plex:abc:10")));
        assert_eq!((e.episode_code().as_deref(), e.progress(), e.production_year), (Some("S01E02"), 0.25, Some(2020)));
        assert_eq!((e.image().unwrap().tag, e.backdrop().unwrap().tag), ("/t".into(), "/a".into()));
        assert_eq!((e.date_created.as_deref(), e.community_rating), (Some("001700000000"), Some(7.5)));
        assert_eq!(e.genres, ["Δράμα"]);
        let series = series_of(&e).unwrap();
        assert_eq!((series.title(), series.image().unwrap().tag.as_str()), ("Σειρά", "/g"));
    }

    #[test]
    fn a_series_is_watched_when_every_episode_is() {
        let show = |seen: i64| item("m", &json!({ "type": "show", "ratingKey": 5, "leafCount": 3, "viewedLeafCount": seen, "viewCount": 1 }));
        assert!(!show(2).unwrap().played() && show(3).unwrap().played());
        assert!(item("m", &json!({ "type": "track", "ratingKey": 5 })).is_none());
    }
}
