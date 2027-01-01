//! The names a track's makers gave it: its title and artist as MusicBrainz
//! keeps them, found by the track's sound (AcoustID) or, without a match by
//! sound, by its tags. Shown in the lists and found by search in place of a
//! file's tags gone wrong ("warner__chappell_productions_-_get_some"); the
//! files themselves are not touched (the Organizer writes tags, asked).
//!
//! Kept by the track's own id (identity.rs) in `library-names.json`, so a
//! renamed or upgraded file keeps its names. Looked up in the background,
//! one track after another at MusicBrainz's pace; a track not found is
//! asked again after a month.
//!
//! When a name found is shown (sure enough, agreeing with good tags) and
//! which title is shown are rules (`rules/30-library.js`: `library_names_*`).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::RwLock;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::rule;

/// A track not found is asked again after this, seconds.
pub const RETRY_S: u64 = 30 * 86_400;
/// Below this sureness a match is not shown (the rules' `library_names_sure`;
/// without their answer, none is).
pub fn sure() -> f64 {
    rule::call("library_names_sure", &Value::Null).and_then(|v| v.as_f64()).unwrap_or(f64::INFINITY)
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Name {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub year: Option<u32>,
    pub mbid: String,
    pub sure: f64,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Store {
    /// Off: no lookups (the names found stay shown).
    off: bool,
    names: HashMap<String, Name>,
    /// Tracks looked up and not found, and when.
    tried: HashMap<String, u64>,
}

pub struct Names {
    file: Option<PathBuf>,
    s: RwLock<Store>,
}

fn now_s() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

impl Names {
    pub fn open(file: Option<PathBuf>) -> Names {
        let s = file.as_ref().and_then(|f| std::fs::read(f).ok()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Names { file, s: RwLock::new(s) }
    }

    fn save(&self) {
        let Some(f) = &self.file else { return };
        let b = serde_json::to_vec(&*self.s.read().unwrap_or_else(|p| p.into_inner()));
        let tmp = f.with_extension("json.tmp");
        if b.ok().is_some_and(|b| std::fs::write(&tmp, b).is_ok()) {
            let _ = std::fs::rename(&tmp, f);
        }
    }

    pub fn on(&self) -> bool {
        !self.s.read().unwrap_or_else(|p| p.into_inner()).off
    }

    pub fn set_on(&self, on: bool) {
        self.s.write().unwrap_or_else(|p| p.into_inner()).off = !on;
        self.save();
    }

    /// The names to show for a track (sure enough), if found.
    pub fn of(&self, id: &str) -> Option<Name> {
        if id.is_empty() {
            return None;
        }
        let sure = sure();
        self.s.read().unwrap_or_else(|p| p.into_inner()).names.get(id).filter(|n| n.sure >= sure).cloned()
    }

    /// The names to show for tracks (id, own title, own artist), in one call
    /// of the rules (`library_names_shown`: sure enough, and when the tags
    /// look like proper tags the names share a word with the tags' artist):
    /// per track the names and the title to show, or None.
    pub fn shown(&self, items: &[(&str, &str, &str)]) -> Vec<Option<(Name, String)>> {
        let mut out: Vec<Option<(Name, String)>> = vec![None; items.len()];
        let found: Vec<(usize, Name)> = {
            let s = self.s.read().unwrap_or_else(|p| p.into_inner());
            items.iter().enumerate().filter(|(_, (id, _, _))| !id.is_empty()).filter_map(|(i, (id, _, _))| Some((i, s.names.get(*id)?.clone()))).collect()
        };
        if found.is_empty() {
            return out;
        }
        let arg: Vec<Value> = found
            .iter()
            .map(|(i, n)| json!({ "n": { "title": n.title, "artist": n.artist, "sure": n.sure }, "title": items[*i].1, "artist": items[*i].2 }))
            .collect();
        let Some(Value::Array(shown)) = rule::call("library_names_shown", &json!({ "items": arg })) else { return out };
        if shown.len() == found.len() {
            for ((i, n), t) in found.into_iter().zip(shown) {
                if let Value::String(t) = t {
                    out[i] = Some((n, t));
                }
            }
        }
        out
    }

    /// Whether a track is to be looked up now.
    pub fn wanted(&self, id: &str, now: u64) -> bool {
        let s = self.s.read().unwrap_or_else(|p| p.into_inner());
        !id.is_empty() && !s.names.contains_key(id) && s.tried.get(id).is_none_or(|t| now.saturating_sub(*t) >= RETRY_S)
    }

    /// A lookup's answer (None: not found).
    pub fn found(&self, id: &str, n: Option<Name>) {
        {
            let mut s = self.s.write().unwrap_or_else(|p| p.into_inner());
            match n {
                Some(n) => {
                    s.tried.remove(id);
                    s.names.insert(id.to_string(), n);
                }
                None => {
                    s.tried.insert(id.to_string(), now_s());
                }
            }
        }
        self.save();
    }

    /// Found / looked up.
    pub fn progress(&self) -> (usize, usize) {
        let s = self.s.read().unwrap_or_else(|p| p.into_inner());
        let sure = sure();
        (s.names.values().filter(|n| n.sure >= sure).count(), s.names.len() + s.tried.len())
    }
}

/// The title to show: MusicBrainz's, without a version in brackets the
/// file's own title does not name ("Ayo Technology (radio edit)" for a file
/// called "Ayo Technology": the sound matched several takes of the song, the
/// version is not known).
/// The rules' `library_names_title`; without their answer, MusicBrainz's.
pub fn shown_title(mb: &str, file: &str) -> String {
    rule::call("library_names_title", &json!({ "mb": mb, "file": file }))
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_else(|| mb.to_string())
}

/// The names of the best match, when sure enough.
pub fn name_of(c: &aura_organizer::matcher::Choice) -> Option<Name> {
    (c.confidence >= sure() && !c.title.trim().is_empty() && !c.artist.trim().is_empty()).then(|| Name {
        title: c.title.clone(),
        artist: c.artist.clone(),
        album: c.album.clone(),
        year: c.year,
        mbid: c.recording.clone(),
        sure: c.confidence,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_version_the_file_does_not_name_is_not_shown() {
        assert_eq!(shown_title("Ayo Technology (radio edit)", "Ayo Technology"), "Ayo Technology");
        assert_eq!(shown_title("Get Some (Original Mix)", "Get Some (Original Mix)"), "Get Some (Original Mix)");
        assert_eq!(shown_title("One [live]", "one - Live at Wembley"), "One [live]");
        assert_eq!(shown_title("Nicole Kidman", "NICOLE KIDMAN"), "Nicole Kidman");
        assert_eq!(shown_title("(Untitled)", ""), "(Untitled)");
    }

    #[test]
    fn a_name_found_is_shown_and_one_not_found_waits_a_month() {
        let n = Names::open(None);
        assert!(n.wanted("t1", 100));
        n.found("t1", Some(Name { title: "Get Some".into(), artist: "Warner & Chappell Productions".into(), sure: 0.95, ..Default::default() }));
        assert_eq!(n.of("t1").unwrap().title, "Get Some");
        assert!(!n.wanted("t1", 100));
        n.found("t2", None);
        assert!(n.of("t2").is_none());
        assert!(!n.wanted("t2", now_s()));
        assert!(n.wanted("t2", now_s() + RETRY_S));
        n.found("t3", Some(Name { title: "X".into(), artist: "Y".into(), sure: 0.5, ..Default::default() }));
        assert!(n.of("t3").is_none(), "not sure enough");
        assert_eq!(n.progress(), (1, 3));
    }

    #[test]
    fn names_are_shown_for_many_tracks_in_one_call() {
        let n = Names::open(None);
        n.found("t1", Some(Name { title: "Yeah 3x".into(), artist: "Chris Brown".into(), sure: 0.9, ..Default::default() }));
        n.found("t2", Some(Name { title: "Get Some (Original Mix)".into(), artist: "W".into(), sure: 0.9, ..Default::default() }));
        let s = n.shown(&[("t1", "Closer", "The Chainsmokers"), ("t2", "get_some", ""), ("t3", "x", "y"), ("", "a", "b")]);
        assert!(s[0].is_none(), "another artist than good tags");
        assert_eq!(s[1].as_ref().map(|(_, t)| t.as_str()), Some("Get Some"));
        assert!(s[2].is_none() && s[3].is_none());
    }
}

/// Whether names found for a track agree with its own tags: when the tags
/// look like proper tags (not a file's name, not "Unknown Artist") the names
/// must share a word with the tags' artist. A match by sound can be wrong
/// (Anton 24.12: Closer by The Chainsmokers named "Yeah 3×" by Chris Brown,
/// at 0.81). The rules' `library_names_fits`; without their answer, no.
pub fn fits(n: &Name, title: &str, artist: &str) -> bool {
    rule::call("library_names_fits", &json!({ "n": { "title": n.title, "artist": n.artist, "sure": n.sure }, "title": title, "artist": artist }))
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}

#[cfg(test)]
mod fits_tests {
    use super::*;

    fn name(title: &str, artist: &str) -> Name {
        Name { title: title.into(), artist: artist.into(), sure: 0.9, ..Default::default() }
    }

    #[test]
    fn a_name_by_sound_that_has_another_artist_than_good_tags_is_not_shown() {
        assert!(!fits(&name("Yeah 3×", "Chris Brown"), "Closer", "The Chainsmokers ft. Halsey"));
        assert!(!fits(&name("Somebody on the Outside", "oneboredjeu"), "Outside (feat. Ellie Goulding)", "Calvin Harris feat. Ellie Goulding"));
        assert!(fits(&name("Closer", "The Chainsmokers feat. Halsey"), "Closer", "The Chainsmokers ft. Halsey"));
    }

    #[test]
    fn tags_gone_wrong_take_the_name_by_sound() {
        assert!(fits(&name("Get Some", "Warner & Chappell Productions"), "warner__chappell_productions_-_get_some", ""));
        assert!(fits(&name("Song", "Band"), "Track 01", "Unknown Artist"));
        assert!(fits(&name("Song", "Band"), "", ""));
    }
}
