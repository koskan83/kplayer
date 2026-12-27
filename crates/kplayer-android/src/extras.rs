//! Subtitles from other sites and television, for Kotlin.

use kplayer_jellyfin::Item;
use kplayer_subs::{Answer, Found, Keys, Query};
use serde_json::{Value, json};

pub fn keys(r: &Value) -> Keys {
    let key = |name: &str| r[name].as_str().unwrap_or("").to_string();
    Keys { opensubtitles: key("opensubtitles"), subdl: key("subdl") }
}

/// What the server knows about the video says more than its name.
pub fn query(name: &str, item: Option<&Item>) -> Query {
    let mut query = Query::parse(name);
    let Some(item) = item else { return query };
    if item.kind == "Episode" {
        if let Some(series) = &item.series_name {
            query.title.clone_from(series);
        }
        // That of the episode, not of the series.
        query.year = None;
        query.season = item.parent_index_number.or(query.season);
        query.episode = item.index_number.or(query.episode);
    } else {
        if let Some(title) = &item.name {
            query.title.clone_from(title);
        }
        query.year = item.production_year.or(query.year);
        (query.season, query.episode) = (None, None);
    }
    query
}

/// The address stays here: Kotlin asks for a download by id.
pub fn found_json(title: &str, answer: &Answer) -> Value {
    let one = |f: &Found| json!({ "provider": f.provider, "id": f.id, "name": f.name, "language": f.language, "exact": f.exact });
    json!({ "title": title, "found": answer.found.iter().map(one).collect::<Vec<_>>(), "problems": answer.problems })
}

pub fn channels_json(answer: &kplayer_tv::Answer) -> Value {
    let one = |c: &kplayer_tv::Channel| {
        json!({
            "id": c.id, "name": c.name, "group": c.group, "logo": c.logo, "url": c.url,
            "user_agent": c.user_agent, "referrer": c.referrer, "quality": c.quality,
            "geo_blocked": c.geo_blocked, "part_time": c.part_time,
        })
    };
    json!({ "channels": answer.channels.iter().map(one).collect::<Vec<_>>(), "problems": answer.problems })
}
