use crate::Session;
use serde::Deserialize;
use std::collections::HashMap;

pub const TICKS_PER_SECOND: f64 = 10_000_000.0;

pub(crate) fn seconds_to_ticks(seconds: f64) -> i64 {
    (seconds.max(0.0) * TICKS_PER_SECOND) as i64
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct PublicInfo {
    #[serde(default)]
    pub server_name: String,
    pub version: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct QuickConnect {
    pub secret: String,
    pub code: String,
    #[serde(default)]
    pub authenticated: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct AuthResult {
    access_token: String,
    user: User,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct User {
    id: String,
    name: String,
}

impl From<AuthResult> for Session {
    fn from(a: AuthResult) -> Self {
        Session { user_id: a.user.id, user_name: a.user.name, token: a.access_token }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct ItemList {
    pub items: Vec<Item>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Item {
    pub id: String,
    pub name: Option<String>,
    #[serde(rename = "Type")]
    pub kind: String,
    pub collection_type: Option<String>,
    pub overview: Option<String>,
    pub production_year: Option<i32>,
    pub run_time_ticks: Option<i64>,
    /// When it came to the library: text that is in the order of time within one server.
    pub date_created: Option<String>,
    /// From 0 to 10.
    pub community_rating: Option<f32>,
    pub genres: Vec<String>,
    pub index_number: Option<i32>,
    pub parent_index_number: Option<i32>,
    pub series_name: Option<String>,
    pub series_id: Option<String>,
    pub season_name: Option<String>,
    pub image_tags: Option<HashMap<String, String>>,
    pub series_primary_image_tag: Option<String>,
    /// Large landscape pictures, of this item or of the series it belongs to.
    pub backdrop_image_tags: Vec<String>,
    pub parent_backdrop_item_id: Option<String>,
    pub parent_backdrop_image_tags: Vec<String>,
    pub user_data: Option<UserData>,
    /// Prepared preview pictures: by media source, then by width.
    pub trickplay: Option<HashMap<String, HashMap<String, TrickplayInfo>>>,
    /// The id of the library it is in, where the server says so. Jellyfin does not.
    #[serde(skip)]
    pub library: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct TrickplayInfo {
    pub width: u32,
    pub height: u32,
    /// Pictures in a row and in a column of one sheet.
    pub tile_width: u32,
    pub tile_height: u32,
    pub thumbnail_count: u32,
    /// Milliseconds between pictures.
    pub interval: u32,
}

/// The preview pictures of one video, in the size that suits the seek bar.
#[derive(Debug, Clone, PartialEq)]
pub struct Trickplay {
    pub item_id: String,
    pub media_source_id: String,
    pub info: TrickplayInfo,
}

/// Which sheet a picture is on, and its place there in pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    pub sheet: u32,
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl Trickplay {
    pub fn frame(&self, seconds: f64) -> Option<Frame> {
        let i = &self.info;
        let per_sheet = i.tile_width.checked_mul(i.tile_height).filter(|n| *n > 0)?;
        if i.interval == 0 || i.thumbnail_count == 0 {
            return None;
        }
        // The last picture stands for whatever comes after it.
        let n = ((seconds.max(0.0) * 1000.0 / f64::from(i.interval)) as u32).min(i.thumbnail_count - 1);
        let place = n % per_sheet;
        Some(Frame {
            sheet: n / per_sheet,
            x: place % i.tile_width * i.width,
            y: place / i.tile_width * i.height,
            width: i.width,
            height: i.height,
        })
    }
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct UserData {
    pub playback_position_ticks: i64,
    pub played: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ImageRef {
    pub item_id: String,
    pub kind: &'static str,
    pub tag: String,
}

impl Item {
    pub fn title(&self) -> &str {
        self.name.as_deref().unwrap_or("")
    }

    pub fn is_playable(&self) -> bool {
        matches!(self.kind.as_str(), "Movie" | "Episode" | "Video" | "MusicVideo")
    }

    /// The series of a season or an episode, as far as it is described there.
    pub fn series(&self) -> Option<Item> {
        if !matches!(self.kind.as_str(), "Season" | "Episode") {
            return None;
        }
        let id = self.series_id.clone()?;
        let poster = self.series_primary_image_tag.clone().map(|tag| HashMap::from([("Primary".into(), tag)]));
        Some(Item {
            id,
            name: Some(self.series_name.clone()?),
            kind: "Series".into(),
            image_tags: poster,
            parent_backdrop_item_id: self.parent_backdrop_item_id.clone(),
            parent_backdrop_image_tags: self.parent_backdrop_image_tags.clone(),
            ..Default::default()
        })
    }

    /// "S01E02", when the server knows the numbers.
    pub fn episode_code(&self) -> Option<String> {
        Some(format!("S{:02}E{:02}", self.parent_index_number?, self.index_number?))
    }

    pub fn duration(&self) -> f64 {
        self.run_time_ticks.unwrap_or(0) as f64 / TICKS_PER_SECOND
    }

    pub fn resume_position(&self) -> f64 {
        self.user_data.as_ref().map_or(0.0, |u| u.playback_position_ticks as f64 / TICKS_PER_SECOND)
    }

    pub fn played(&self) -> bool {
        self.user_data.as_ref().is_some_and(|u| u.played)
    }

    /// Fraction watched, from 0 to 1.
    pub fn progress(&self) -> f64 {
        if self.duration() > 0.0 { (self.resume_position() / self.duration()).clamp(0.0, 1.0) } else { 0.0 }
    }

    fn is_special(&self) -> bool {
        self.parent_index_number == Some(0)
    }

    /// The one to play after this, from a list that begins with this one.
    /// Specials lie between the seasons in some lists; the two are not mixed.
    pub fn next_in(&self, episodes: Vec<Item>) -> Option<Item> {
        episodes.into_iter().skip(1).find(|e| e.is_special() == self.is_special())
    }

    /// Preview pictures for this version of the video, about 320 pixels wide where there is a choice.
    pub fn trickplay_for(&self, media_source_id: &str) -> Option<Trickplay> {
        let plain = |id: &str| id.replace('-', "").to_ascii_lowercase();
        let (_, sizes) = self.trickplay.as_ref()?.iter().find(|(id, _)| plain(id) == plain(media_source_id))?;
        let info = sizes.values().filter(|i| i.width > 0 && i.height > 0).min_by_key(|i| i.width.abs_diff(320))?;
        Some(Trickplay { item_id: self.id.clone(), media_source_id: media_source_id.into(), info: info.clone() })
    }

    /// A large landscape picture without text.
    pub fn backdrop(&self) -> Option<ImageRef> {
        let (id, tag) = match self.backdrop_image_tags.first() {
            Some(tag) => (&self.id, tag),
            None => (self.parent_backdrop_item_id.as_ref()?, self.parent_backdrop_image_tags.first()?),
        };
        Some(ImageRef { item_id: id.clone(), kind: "Backdrop", tag: tag.clone() })
    }

    /// Main picture: a poster, or a still for episodes.
    pub fn image(&self) -> Option<ImageRef> {
        let own = self.image_tags.as_ref().and_then(|t| t.get("Primary"));
        if let Some(tag) = own {
            return Some(ImageRef { item_id: self.id.clone(), kind: "Primary", tag: tag.clone() });
        }
        Some(ImageRef {
            item_id: self.series_id.clone()?,
            kind: "Primary",
            tag: self.series_primary_image_tag.clone()?,
        })
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct PlaybackInfo {
    #[serde(default)]
    pub media_sources: Vec<MediaSource>,
    pub play_session_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct MediaSource {
    pub id: String,
    #[serde(default)]
    pub media_streams: Vec<MediaStream>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub(crate) struct MediaStream {
    #[serde(rename = "Type")]
    pub kind: String,
    pub index: i32,
    pub codec: Option<String>,
    pub language: Option<String>,
    pub display_title: Option<String>,
    pub is_external: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Subtitle {
    pub url: String,
    pub title: String,
    pub language: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Stream {
    pub url: String,
    pub item_id: String,
    pub media_source_id: String,
    pub play_session_id: String,
    /// Subtitle files stored beside the video on the server.
    pub subtitles: Vec<Subtitle>,
    pub embedded_languages: Vec<String>,
    /// Addresses of the text of each subtitle inside the video, in order.
    pub embedded: Vec<String>,
    /// Seconds, for servers that want to hear it with every report; otherwise 0.
    pub duration: f64,
}

pub fn is_greek(language: &str) -> bool {
    matches!(language.to_ascii_lowercase().as_str(), "el" | "ell" | "gre" | "gr")
}

pub fn is_english(language: &str) -> bool {
    matches!(language.to_ascii_lowercase().as_str(), "en" | "eng")
}

impl Stream {
    pub fn has_greek(&self) -> bool {
        self.embedded_languages.iter().chain(self.subtitles.iter().map(|s| &s.language)).any(|l| is_greek(l))
    }

    /// External subtitle to switch on. Greek beats English; at equal language the
    /// embedded track, which mpv picks by itself, is kept.
    pub fn preferred_subtitle(&self) -> Option<usize> {
        for matches in [is_greek, is_english] {
            if self.embedded_languages.iter().any(|l| matches(l)) {
                return None;
            }
            if let Some(i) = self.subtitles.iter().position(|s| matches(&s.language)) {
                return Some(i);
            }
        }
        None
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Report {
    Started,
    Progress,
    Stopped,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stream(external: &[&str], embedded: &[&str]) -> Stream {
        Stream {
            url: String::new(),
            item_id: String::new(),
            media_source_id: String::new(),
            play_session_id: String::new(),
            subtitles: external
                .iter()
                .map(|l| Subtitle { url: String::new(), title: String::new(), language: l.to_string() })
                .collect(),
            embedded_languages: embedded.iter().map(|l| l.to_string()).collect(),
            embedded: Vec::new(),
            duration: 0.0,
        }
    }

    #[test]
    fn greek_subtitles_win() {
        assert_eq!(stream(&["eng", "ell"], &["eng"]).preferred_subtitle(), Some(1));
        assert_eq!(stream(&["ell"], &["gre"]).preferred_subtitle(), None);
        assert!(stream(&["ell"], &[]).has_greek() && stream(&[], &["gre"]).has_greek());
        assert!(!stream(&["eng"], &["fre"]).has_greek());
        assert_eq!(stream(&["fre", "eng"], &[]).preferred_subtitle(), Some(1));
        assert_eq!(stream(&["eng"], &["eng"]).preferred_subtitle(), None);
        assert_eq!(stream(&["fre"], &[]).preferred_subtitle(), None);
    }

    #[test]
    fn finds_the_preview_picture() {
        let item: Item = serde_json::from_str(
            r#"{"Id":"m","Trickplay":{"AB-cd":{
                "160":{"Width":160,"Height":90,"TileWidth":10,"TileHeight":10,"ThumbnailCount":700,"Interval":10000},
                "320":{"Width":320,"Height":180,"TileWidth":10,"TileHeight":10,"ThumbnailCount":700,"Interval":10000}}}}"#,
        )
        .unwrap();
        assert_eq!(item.trickplay_for("other"), None);
        let t = item.trickplay_for("abcd").unwrap();
        assert_eq!(t.frame(0.0), Some(Frame { sheet: 0, x: 0, y: 0, width: 320, height: 180 }));
        // Picture 123: the second sheet, third row, fourth column.
        assert_eq!(t.frame(1239.9), Some(Frame { sheet: 1, x: 960, y: 360, width: 320, height: 180 }));
        assert_eq!(t.frame(1e9).unwrap().sheet, 6);
        let empty = Trickplay { info: TrickplayInfo::default(), ..t };
        assert_eq!(empty.frame(5.0), None);
    }

    #[test]
    fn next_episode_does_not_mix_in_specials() {
        let e = |season, n: i32| Item { id: format!("{season}-{n}"), parent_index_number: Some(season), ..Default::default() };
        let next = |list: &[Item]| list[0].next_in(list.to_vec()).map(|i| i.id);
        assert_eq!(next(&[e(1, 9), e(0, 1), e(2, 1)]).as_deref(), Some("2-1"));
        assert_eq!(next(&[e(0, 2), e(1, 1)]), None);
        assert_eq!(next(&[e(3, 1)]), None);
    }

    #[test]
    fn episode_falls_back_to_series_poster() {
        let item: Item = serde_json::from_str(
            r#"{"Id":"e","Name":null,"Type":"Episode","IndexNumber":2,"ParentIndexNumber":1,"ImageTags":{},
                "SeriesId":"s","SeriesPrimaryImageTag":"t","RunTimeTicks":100,"UserData":{"PlaybackPositionTicks":25}}"#,
        )
        .unwrap();
        assert_eq!(item.image().unwrap().item_id, "s");
        assert_eq!(item.episode_code().as_deref(), Some("S01E02"));
        assert_eq!(item.progress(), 0.25);
        assert_eq!(item.title(), "");
    }
}
