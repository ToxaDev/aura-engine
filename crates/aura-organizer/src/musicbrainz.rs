//! MusicBrainz, read: a recording with every release it is on (the release's
//! group, type, date and where on it the track sits), parsed from the web
//! service's JSON. About one call a second; the answers are cached. Written
//! back as the same JSON, they are what the rules (`rules/20-organizer.js`)
//! choose from.

use serde::{Deserialize, Serialize};

pub const BASE: &str = "https://musicbrainz.org/ws/2";

/// One recording's releases: the lookup the matcher works from.
pub fn recording_url(id: &str) -> String {
    format!("{BASE}/recording/{id}?inc=releases+release-groups+artist-credits+media&fmt=json")
}

/// A search by artist and title (for a file AcoustID does not know but whose
/// tags or name say what it is).
pub fn search_url(artist: &str, title: &str) -> String {
    let q = format!("recording:\"{}\" AND artist:\"{}\"", lucene(title), lucene(artist));
    format!("{BASE}/recording?query={}&limit=10&fmt=json", url_encode(&q))
}

fn lucene(s: &str) -> String {
    s.chars().filter(|c| !matches!(c, '"' | '\\')).collect()
}

pub fn url_encode(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            o.push(b as char);
        } else {
            o.push_str(&format!("%{b:02X}"));
        }
    }
    o
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct Credit {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub joinphrase: String,
    #[serde(default)]
    pub artist: Option<ArtistRef>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct ArtistRef {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(rename = "sort-name", default)]
    pub sort_name: String,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct Recording {
    pub id: String,
    #[serde(default)]
    pub title: String,
    /// Milliseconds.
    #[serde(default)]
    pub length: Option<u64>,
    #[serde(rename = "artist-credit", default)]
    pub artist_credit: Vec<Credit>,
    #[serde(rename = "first-release-date", default)]
    pub first_release_date: Option<String>,
    #[serde(default)]
    pub releases: Vec<Release>,
    /// Search answers only.
    #[serde(default)]
    pub score: Option<u32>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct Release {
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub date: Option<String>,
    #[serde(default)]
    pub country: Option<String>,
    #[serde(rename = "artist-credit", default)]
    pub artist_credit: Vec<Credit>,
    #[serde(rename = "release-group", default)]
    pub release_group: Option<ReleaseGroup>,
    #[serde(default)]
    pub media: Vec<Medium>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct ReleaseGroup {
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(rename = "primary-type", default)]
    pub primary_type: Option<String>,
    #[serde(rename = "secondary-types", default)]
    pub secondary_types: Vec<String>,
    #[serde(rename = "first-release-date", default)]
    pub first_release_date: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct Medium {
    #[serde(default)]
    pub position: u32,
    #[serde(default)]
    pub format: Option<String>,
    #[serde(rename = "track-count", default)]
    pub track_count: u32,
    #[serde(default)]
    pub tracks: Vec<Track>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct Track {
    pub id: String,
    #[serde(default)]
    pub number: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub length: Option<u64>,
    #[serde(default)]
    pub position: u32,
}

#[derive(Deserialize)]
struct Search {
    #[serde(default)]
    recordings: Vec<Recording>,
}

pub fn parse_recording(body: &[u8]) -> Result<Recording, String> {
    serde_json::from_slice(body).map_err(|e| format!("MusicBrainz answer: {e}"))
}

pub fn parse_search(body: &[u8]) -> Result<Vec<Recording>, String> {
    serde_json::from_slice::<Search>(body).map(|s| s.recordings).map_err(|e| format!("MusicBrainz answer: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_recording_with_its_releases_reads() {
        let r = parse_recording(include_bytes!("../tests/fixtures/mb-get-lucky-album.json")).unwrap();
        assert_eq!(r.title, "Get Lucky");
        assert_eq!(r.length, Some(369000));
        assert_eq!(r.artist_credit[0].name, "Daft Punk");
        assert_eq!(r.releases.len(), 6);
        let ram = &r.releases[2];
        let g = ram.release_group.as_ref().unwrap();
        assert_eq!(g.primary_type.as_deref(), Some("Album"));
        assert_eq!(ram.media[0].tracks[0].position, 8);
        assert_eq!(ram.media[0].track_count, 13);
        // Nulls read as none.
        let radio = parse_recording(include_bytes!("../tests/fixtures/mb-get-lucky-radio.json")).unwrap();
        assert!(radio.releases[3].status.is_none());
        assert!(radio.releases[3].media[0].tracks[0].length.is_none());
    }

    #[test]
    fn dates_and_urls() {
        assert_eq!(
            search_url("Кино", "Группа \"крови\""),
            format!("{BASE}/recording?query={}&limit=10&fmt=json", url_encode("recording:\"Группа крови\" AND artist:\"Кино\""))
        );
        assert!(recording_url("x").contains("inc=releases+release-groups+artist-credits+media"));
    }
}
