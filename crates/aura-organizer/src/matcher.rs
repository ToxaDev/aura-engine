//! Which release a file belongs to. A recording is on many releases: the
//! album, the single, a remaster, twenty compilations. The rule: the original
//! studio album first, then the single or EP; a compilation, live record or
//! soundtrack only when the file's folder-mates are on it too. The track's
//! length on the release must fit the file (a radio edit is not the album
//! cut). The year written is the release group's first one.

use std::collections::HashMap;

use crate::musicbrainz::{self as mb, Recording, Release};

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

/// Seconds a track on a release may differ from the file and still be it.
const FITS: f64 = 10.0;
const CLOSE: f64 = 3.0;

fn kind(r: &Release) -> String {
    let g = r.release_group.as_ref();
    let sec = g.map(|g| g.secondary_types.clone()).unwrap_or_default();
    if let Some(s) = sec.first() {
        return s.clone();
    }
    g.and_then(|g| g.primary_type.clone()).unwrap_or_else(|| "Other".into())
}

/// The track's length on a release, seconds.
fn length_on(r: &Release, rec: &Recording) -> Option<f64> {
    r.media.iter().flat_map(|m| &m.tracks).find_map(|t| t.length).or(rec.length).map(|ms| ms as f64 / 1000.0)
}

fn fits(r: &Release, rec: &Recording, file_s: Option<f64>) -> bool {
    match (file_s, length_on(r, rec)) {
        (Some(f), Some(l)) => (f - l).abs() <= FITS,
        _ => true,
    }
}

/// The release groups a file could be on (for the folder's votes).
pub fn groups(rec: &Recording, file_s: Option<f64>) -> Vec<String> {
    let mut v: Vec<String> = rec
        .releases
        .iter()
        .filter(|r| fits(r, rec, file_s))
        .filter_map(|r| r.release_group.as_ref().map(|g| g.id.clone()))
        .collect();
    v.sort();
    v.dedup();
    v
}

/// A release's worth for a file; `votes` = the share of the file's folder-mates
/// that could be on each release group.
fn worth(r: &Release, rec: &Recording, file_s: Option<f64>, votes: &HashMap<String, f64>) -> f64 {
    if !fits(r, rec, file_s) {
        return f64::NEG_INFINITY;
    }
    let mut w = 0.0;
    w += match r.status.as_deref() {
        Some("Official") => 2.0,
        Some("Promotion") => -2.0,
        Some("Bootleg") => -4.0,
        Some("Pseudo-Release") => -3.0,
        _ => 0.0,
    };
    let g = r.release_group.as_ref();
    w += match g.and_then(|g| g.primary_type.as_deref()) {
        Some("Album") => 3.0,
        Some("EP") => 2.0,
        Some("Single") => 1.5,
        _ => 0.0,
    };
    for s in g.map(|g| g.secondary_types.as_slice()).unwrap_or(&[]) {
        w -= match s.as_str() {
            "Compilation" | "DJ-mix" => 3.0,
            "Live" | "Soundtrack" | "Remix" | "Demo" => 2.0,
            _ => 1.0,
        };
    }
    if mb::credit_text(&r.artist_credit) == "Various Artists" {
        w -= 1.0;
    }
    if let (Some(f), Some(l)) = (file_s, length_on(r, rec)) {
        if (f - l).abs() > CLOSE {
            w -= 1.5;
        }
    }
    // A CD or a file is numbered 1..N; a record's sides (A1, C2) are not.
    let numbered = r.media.iter().flat_map(|m| &m.tracks).all(|t| t.number.chars().all(|c| c.is_ascii_digit()));
    if numbered {
        w += 0.3;
    }
    if let Some(v) = g.and_then(|g| votes.get(&g.id)) {
        w += 6.0 * v;
    }
    w
}

/// The best release for a file heard as `rec` with `sound` sureness (AcoustID
/// score, or less for a match by tags). None when no release fits its length.
pub fn choose(rec: &Recording, file_s: Option<f64>, sound: f64, votes: &HashMap<String, f64>) -> Option<Choice> {
    let mut scored: Vec<(f64, &Release)> = rec.releases.iter().map(|r| (worth(r, rec, file_s, votes), r)).collect();
    scored.retain(|(w, _)| w.is_finite());
    // Best worth; then the earliest group; then the earliest release of it.
    scored.sort_by(|(wa, a), (wb, b)| {
        wb.total_cmp(wa)
            .then_with(|| mb::date_key(&a.release_group.as_ref().and_then(|g| g.first_release_date.clone())).cmp(&mb::date_key(&b.release_group.as_ref().and_then(|g| g.first_release_date.clone()))))
            .then_with(|| mb::date_key(&a.date).cmp(&mb::date_key(&b.date)))
    });
    let &(best_w, r) = scored.first()?;
    let g = r.release_group.as_ref();
    let rg = g.map(|g| g.id.clone()).unwrap_or_default();

    // One line per other group, its best release.
    let mut others: Vec<Other> = Vec::new();
    let mut runner_up = f64::NEG_INFINITY;
    let mut seen = vec![rg.clone()];
    let mut all: Vec<(f64, &Release)> = rec.releases.iter().map(|r| (worth(r, rec, file_s, votes), r)).collect();
    all.sort_by(|(a, _), (b, _)| b.total_cmp(a));
    for (w, o) in all {
        let og = o.release_group.as_ref().map(|g| g.id.clone()).unwrap_or_default();
        if seen.contains(&og) {
            continue;
        }
        seen.push(og.clone());
        if w.is_finite() && runner_up == f64::NEG_INFINITY {
            runner_up = w;
        }
        others.push(Other {
            release: o.id.clone(),
            release_group: og,
            album: o.release_group.as_ref().map(|g| g.title.clone()).unwrap_or_else(|| o.title.clone()),
            kind: kind(o),
            date: o.release_group.as_ref().and_then(|g| g.first_release_date.clone()).or(o.date.clone()).unwrap_or_default(),
            length: length_on(o, rec),
            fits: w.is_finite(),
        });
    }

    let (medium, track) = r
        .media
        .iter()
        .find_map(|m| m.tracks.first().map(|t| (m, t)))
        .map(|(m, t)| (Some(m), Some(t)))
        .unwrap_or((None, None));

    let mut confidence = sound;
    if let (Some(f), Some(l)) = (file_s, length_on(r, rec)) {
        if (f - l).abs() > CLOSE {
            confidence *= 0.85;
        }
    }
    // Another group nearly as good: worth a look by the user.
    if best_w - runner_up < 1.0 {
        confidence *= 0.85;
    }
    let artist = mb::credit_text(&rec.artist_credit);
    let album_artist = match mb::credit_text(&r.artist_credit) {
        s if s.is_empty() => artist.clone(),
        s => s,
    };
    Some(Choice {
        recording: rec.id.clone(),
        release: r.id.clone(),
        release_group: rg,
        kind: kind(r),
        title: track.map(|t| t.title.clone()).filter(|t| !t.is_empty()).unwrap_or_else(|| rec.title.clone()),
        artist,
        album: g.map(|g| g.title.clone()).filter(|t| !t.is_empty()).unwrap_or_else(|| r.title.clone()),
        album_artist,
        year: mb::year(&g.and_then(|g| g.first_release_date.clone())).or(mb::year(&r.date)),
        track: track.map(|t| t.position).unwrap_or(0),
        tracks: medium.map(|m| m.track_count).unwrap_or(0),
        disc: medium.map(|m| m.position).unwrap_or(1),
        confidence: confidence.clamp(0.0, 1.0),
        others,
    })
}

/// Sure enough to apply without asking.
pub const SURE: f64 = 0.90;
/// Below this: unknown, left alone.
pub const MAYBE: f64 = 0.60;

#[cfg(test)]
mod tests {
    use super::*;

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
        assert!(c.confidence >= SURE, "{}", c.confidence);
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
