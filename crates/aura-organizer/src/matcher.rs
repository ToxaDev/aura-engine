//! Which release a file belongs to. A recording is on many releases: the
//! album, the single, a remaster, twenty compilations. The rule: the original
//! studio album first, then the single or EP; a compilation, live record or
//! soundtrack only when the file's folder-mates are on it too. The track's
//! length on the release must fit the file (a radio edit is not the album
//! cut). The year written is the release group's first one.
//! The rules are the interface's `rules/20-organizer.js` (`organizer_choose`);
//! here they are called with the recording as MusicBrainz gave it.

use std::collections::HashMap;

use serde_json::json;

use crate::musicbrainz::Recording;
use crate::rules;

/// The tags a file gets from its release.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Choice {
    pub recording: String,
    pub release: String,
    pub release_group: String,
    /// "Album", "Single", "EP", "Compilation", "Live", "Soundtrack"…
    pub kind: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub album_artist: String,
    pub year: Option<u32>,
    pub track: u32,
    pub tracks: u32,
    pub disc: u32,
    /// 0..1: how sure the whole answer is.
    pub confidence: f64,
    /// The other release groups it could be, best first.
    #[serde(default)]
    pub others: Vec<Other>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Other {
    pub release: String,
    pub release_group: String,
    pub album: String,
    pub kind: String,
    pub date: String,
    /// The track's length there, seconds.
    pub length: Option<f64>,
    pub fits: bool,
}

/// The release groups a file could be on (for the folder's votes).
pub fn groups(rec: &Recording, file_s: Option<f64>) -> Vec<String> {
    rules::call("organizer_groups", json!({ "rec": rec, "fileS": file_s })).unwrap_or_default()
}

/// The best release for a file heard as `rec` with `sound` sureness (AcoustID
/// score, or less for a match by tags). None when no release fits its length
/// (or the rules fail).
pub fn choose(rec: &Recording, file_s: Option<f64>, sound: f64, votes: &HashMap<String, f64>) -> Option<Choice> {
    rules::call::<Option<Choice>>("organizer_choose", json!({ "rec": rec, "fileS": file_s, "sound": sound, "votes": votes })).flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::musicbrainz as mb;

    fn album() -> Recording {
        mb::parse_recording(include_bytes!("../tests/fixtures/mb-get-lucky-album.json")).unwrap()
    }
    fn radio() -> Recording {
        mb::parse_recording(include_bytes!("../tests/fixtures/mb-get-lucky-radio.json")).unwrap()
    }

    #[test]
    fn the_album_cut_goes_to_the_original_album_not_the_single_or_a_compilation() {
        let c = choose(&album(), Some(369.0), 0.97, &HashMap::new()).unwrap();
        assert_eq!(c.album, "Random Access Memories");
        assert_eq!(c.kind, "Album");
        assert_eq!(c.album_artist, "Daft Punk");
        assert_eq!(c.artist, "Daft Punk feat. Pharrell Williams & Nile Rodgers");
        assert_eq!((c.track, c.tracks, c.disc), (8, 13, 1));
        assert_eq!(c.year, Some(2013));
        // The CD of 17.05 (first group date, then earliest release, numbered tracks), not the vinyl.
        assert_eq!(c.release, "f6758afb-ecff-410e-8979-b131cfa3c6d3");
        assert!(c.confidence >= 0.90, "{}", c.confidence);
        assert!(c.others.iter().any(|o| o.kind == "Single"));
        assert!(c.others.iter().any(|o| o.kind == "Compilation"));
    }

    #[test]
    fn the_radio_edit_goes_to_the_single() {
        let c = choose(&radio(), Some(248.4), 0.95, &HashMap::new()).unwrap();
        assert_eq!(c.kind, "Single");
        assert_eq!(c.album, "Get Lucky");
        // The official single, not the Japanese promo.
        assert_eq!(c.release, "1ddb40a4-d7d7-44f3-8f12-7617484e7983");
        assert_eq!(c.title, "Get Lucky (radio edit)");
    }

    #[test]
    fn a_file_much_longer_than_every_release_finds_none() {
        assert!(choose(&radio(), Some(369.0), 0.95, &HashMap::new()).is_none());
    }

    #[test]
    fn folder_mates_on_a_compilation_keep_it_there() {
        let mut votes = HashMap::new();
        votes.insert("2117a947-593c-4e05-8dad-2014c3d802e9".to_string(), 0.9);
        let c = choose(&radio(), Some(249.3), 0.95, &votes).unwrap();
        assert_eq!(c.album, "Now That’s What I Call Music! 85");
        assert_eq!(c.album_artist, "Various Artists");
        assert_eq!(c.kind, "Compilation");
    }

    #[test]
    fn groups_that_fit_the_length() {
        let g = groups(&radio(), Some(248.0));
        assert!(g.contains(&"9b7ce16c-8310-4cc5-aad5-09893a5a8297".to_string()));
        assert!(groups(&radio(), Some(600.0)).is_empty());
    }
}
