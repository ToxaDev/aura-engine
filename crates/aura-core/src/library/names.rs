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

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::RwLock;

use serde::{Deserialize, Serialize};

/// A track not found is asked again after this, seconds.
pub const RETRY_S: u64 = 30 * 86_400;
/// Below this sureness a match is not shown.
pub const SURE: f64 = 0.8;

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
        self.s.read().unwrap_or_else(|p| p.into_inner()).names.get(id).filter(|n| n.sure >= SURE).cloned()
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
        (s.names.values().filter(|n| n.sure >= SURE).count(), s.names.len() + s.tried.len())
    }
}

/// The title to show: MusicBrainz's, without a version in brackets the
/// file's own title does not name ("Ayo Technology (radio edit)" for a file
/// called "Ayo Technology": the sound matched several takes of the song, the
/// version is not known).
pub fn shown_title(mb: &str, file: &str) -> String {
    let low = file.to_lowercase();
    let mut out = String::new();
    let mut rest = mb;
    while let Some(i) = rest.find(['(', '[']) {
        let close = if rest[i..].starts_with('(') { ')' } else { ']' };
        let Some(j) = rest[i..].find(close).map(|j| i + j) else { break };
        let inner = rest[i + 1..j].trim().to_lowercase();
        out.push_str(&rest[..i]);
        if !inner.is_empty() && low.contains(&inner) {
            out.push_str(&rest[i..=j]);
        }
        rest = &rest[j + 1..];
    }
    out.push_str(rest);
    let t = out.split_whitespace().collect::<Vec<_>>().join(" ");
    if t.is_empty() { mb.to_string() } else { t }
}

/// The names of the best match, when sure enough.
pub fn name_of(c: &aura_organizer::matcher::Choice) -> Option<Name> {
    (c.confidence >= SURE && !c.title.trim().is_empty() && !c.artist.trim().is_empty()).then(|| Name {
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
}
