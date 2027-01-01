//! What years of downloads leave in names and tags: site names, bit rates,
//! "Track 01", underscores for spaces, a track number glued to the front.
//! Cleaned without the network; what is left decides whether a file needs a
//! look. The rules are the interface's `rules/20-organizer.js`; here they are
//! called, and when they fail nothing is taken out.

use serde_json::json;

use crate::rules;

/// Junk inside a bracket, or a bare piece of text.
pub fn is_junk(s: &str) -> bool {
    rules::call("organizer_is_junk", json!(s)).unwrap_or(false)
}

/// For each text: not empty and junk (one call for a file's many fields).
pub fn junk_many(list: &[&str]) -> Vec<bool> {
    rules::call::<Vec<bool>>("organizer_junk_many", json!(list)).filter(|v| v.len() == list.len()).unwrap_or_else(|| vec![false; list.len()])
}

/// The text without junk: bracketed site names and bit rates, a trailing
/// "- www.site.ru", underscores used for spaces, doubled spaces.
pub fn clean(s: &str) -> String {
    rules::call("organizer_clean", json!(s)).unwrap_or_else(|| s.trim().to_string())
}

/// "Track 01", "Audio Track", "Unknown", digits: a title that says nothing.
pub fn is_placeholder(title: &str) -> bool {
    rules::call("organizer_is_placeholder", json!(title)).unwrap_or_else(|| title.trim().is_empty())
}

/// A file name's own guess: "(01. )Artist - Title" → (artist, title), the
/// number and junk taken off.
pub fn split_name(stem: &str) -> (Option<String>, String) {
    rules::call("organizer_split_name", json!(stem)).unwrap_or_else(|| (None, stem.trim().to_string()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Problem {
    JunkInName,
    JunkInTags,
    NoTitle,
    NoArtist,
    NoAlbum,
    NoYear,
    NoCover,
}

/// What is wrong with a file before any lookup.
pub fn problems(stem: &str, title: &str, artist: &str, album: &str, year: &str, comment: &str, has_cover: bool) -> Vec<Problem> {
    let arg = json!({ "stem": stem, "title": title, "artist": artist, "album": album, "year": year, "comment": comment, "hasCover": has_cover });
    rules::call("organizer_problems", arg).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn site_names_and_rates_go() {
        assert_eq!(clean("01_coldplay_-_viva_la_vida_(zaycev.net)"), "01 coldplay - viva la vida");
        assert_eq!(clean("Nothing Else Matters [320kbps]"), "Nothing Else Matters");
        assert_eq!(clean("Metallica - Nothing Else Matters - www.mp3-site.ru"), "Metallica - Nothing Else Matters");
        assert_eq!(clean("Song (muzofon.com) [VBR]"), "Song");
        assert!(is_junk("Downloaded from www.mp3-site.ru"));
        assert!(is_junk(" 320 kbps"));
        assert!(!is_junk("Rock"));
        assert_eq!(junk_many(&["zaycev.net", "Rock", "  "]), vec![true, false, false]);
    }

    #[test]
    fn real_titles_stay() {
        for t in ["Get Lucky (radio edit)", "Time", "Группа крови", "Mr. Brightside", "Ain't No Sunshine (Live)", "1979", "St. Elsewhere", "Heroes [2017 Remaster]", "AC/DC - T.N.T."] {
            assert_eq!(clean(t), t, "{t}");
        }
    }

    #[test]
    fn placeholders() {
        assert!(is_placeholder("Track 01"));
        assert!(is_placeholder("Дорожка 7"));
        assert!(is_placeholder("03"));
        assert!(is_placeholder(""));
        assert!(!is_placeholder("Time"));
        assert!(!is_placeholder("1979 Remastered"));
    }

    #[test]
    fn names_give_artist_and_title() {
        assert_eq!(split_name("01 - Pink Floyd - Time"), (Some("Pink Floyd".into()), "Time".into()));
        assert_eq!(split_name("kino_-_gruppa_krovi"), (Some("kino".into()), "gruppa krovi".into()));
        assert_eq!(split_name("track03"), (None, "track03".into()));
        assert_eq!(split_name("1-05 Money"), (None, "Money".into()));
    }

    #[test]
    fn problems_are_named() {
        let p = problems("01_coldplay_-_viva_la_vida_(zaycev.net)", "Track 01", "", "", "", "Downloaded from www.mp3-site.ru", false);
        assert!(p.contains(&Problem::JunkInName));
        assert!(p.contains(&Problem::JunkInTags));
        assert!(p.contains(&Problem::NoTitle));
        assert!(p.contains(&Problem::NoCover));
        assert!(problems("08. Get Lucky", "Get Lucky", "Daft Punk", "Random Access Memories", "2013", "", true).is_empty());
    }
}
