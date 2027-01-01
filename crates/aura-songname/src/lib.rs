//! Any line of text to a song's artist and title, the junk taken off.
//!
//! In: a file name, a YouTube title, a share text, a hand-typed query, a tag
//! full of site names. Out: [`Parsed`]: artist, title, featured artists, the
//! version ("Live", "Remix": another recording, kept apart), the remaster
//! note and year (same recording), how sure the reading is, and what was
//! thrown away.
//!
//! Three layers, each optional past the first:
//! 1. [`parse`]: rules only, no network. Junk words, sites, brackets, track
//!    numbers, separators, page-title shapes.
//! 2. [`parse_with`]: the same, with [`Hints`]: the artists the library
//!    already has. "Pink Floyd Time" splits; "Time - Pink Floyd" turns round.
//! 3. [`resolve`]: the reading checked against a music catalog the caller
//!    plugs in ([`Catalog`]: MusicBrainz, Last.fm, the library itself), which
//!    gives the canonical spelling and settles what the rules could not.
//!
//! The rules themselves are JavaScript (Anton 25.12): the interface's
//! `rules/10-songname.js`, run by aura-rules, so an interface update changes
//! them with no new build. This crate is their Rust face: the same types and
//! functions as before, each a call to the rules.
//!
//! The crate knows nothing of the app and holds no HTTP client: the host
//! decides where it is used.

mod catalog;
mod clean;
mod fold;
mod split;

pub use catalog::{resolve, Candidate, Catalog, Query};
pub use clean::{clean, Cleaned};
pub use fold::{fold, similarity};
pub use split::Method;

use serde_json::{json, Value};

/// A line read as a song.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Parsed {
    /// None when the line names no artist.
    pub artist: Option<String>,
    /// The title alone: no version, feat., remaster or junk.
    pub title: String,
    /// "feat. …", from either side.
    pub featuring: Vec<String>,
    /// Another recording: "Live", "Radio Edit", "Stargate Remix".
    pub version: Vec<String>,
    /// The same recording, said again: "2011 Remaster", "Mono".
    pub remaster: Option<String>,
    pub year: Option<u32>,
    pub track: Option<u32>,
    pub method: Option<Method>,
    /// 0..1: how sure the reading is. Under 0.6 is worth a catalog check.
    pub confidence: f32,
    /// "Track 01", "Unknown": a title that says nothing.
    pub placeholder: bool,
    /// What was thrown away, for a look: sites, "Official Video", ...
    pub dropped: Vec<String>,
    /// The catalog's ID of the song, when [`resolve`] found one.
    pub id: Option<String>,
}

impl Parsed {
    /// The title with its version, as a tag would hold it: "Song (Live)".
    pub fn full_title(&self) -> String {
        let mut t = self.title.clone();
        for v in &self.version {
            t.push_str(&format!(" ({v})"));
        }
        t
    }

    /// "Artist - Title": a search query or a file name stem.
    pub fn query(&self) -> String {
        match &self.artist {
            Some(a) => format!("{a} - {}", self.title),
            None => self.title.clone(),
        }
    }

    /// Too unsure to act on without a look or a catalog check.
    pub fn needs_check(&self) -> bool {
        self.confidence < 0.6
    }
}

/// What the caller knows: the library's artists, and the artist the context
/// suggests (the folder a file is in, a tag).
#[derive(Clone, Debug, Default)]
pub struct Hints {
    /// As given; the rules fold them.
    artists: Vec<String>,
    /// The artist when the line names none (a file in "Kino/…").
    pub context_artist: Option<String>,
}

impl Hints {
    pub fn new<I: IntoIterator<Item = S>, S: AsRef<str>>(artists: I) -> Self {
        let mut h = Hints::default();
        for a in artists {
            h.add(a.as_ref());
        }
        h
    }

    pub fn add(&mut self, artist: &str) {
        if !artist.trim().is_empty() {
            self.artists.push(artist.to_string());
        }
    }

    pub fn with_context(mut self, artist: Option<&str>) -> Self {
        self.context_artist = artist.map(str::to_string).filter(|a| !a.trim().is_empty());
        self
    }

    /// No artist the rules can use (a name of two letters or more).
    pub fn is_empty(&self) -> bool {
        self.artists.is_empty() || call("songname_hints_empty", &json!(self.artists)).and_then(|v| v.as_bool()).unwrap_or(true)
    }

    pub fn knows(&self, name: &str) -> bool {
        !self.artists.is_empty() && call("songname_knows", &json!({ "artists": self.artists, "name": name })).and_then(|v| v.as_bool()).unwrap_or(false)
    }
}

/// A rule's answer, or None when the rules' engine failed (told once).
pub(crate) fn call(name: &str, arg: &Value) -> Option<Value> {
    match aura_rules::call(name, arg) {
        Ok(v) => Some(v),
        Err(e) => {
            static TOLD: std::sync::Once = std::sync::Once::new();
            TOLD.call_once(|| eprintln!("aura-songname: rule {name} failed: {e}"));
            None
        }
    }
}

/// `line` read with rules only.
pub fn parse(line: &str) -> Parsed {
    parse_with(line, &Hints::default())
}

/// `line` read with rules and what the library knows.
pub fn parse_with(line: &str, hints: &Hints) -> Parsed {
    parse_many(&[line], hints).pop().unwrap_or_else(|| unread(line))
}

/// Many lines read at once, with the same hints: one call to the rules.
pub fn parse_many<S: AsRef<str>>(lines: &[S], hints: &Hints) -> Vec<Parsed> {
    let list: Vec<&str> = lines.iter().map(AsRef::as_ref).collect();
    let arg = json!({ "lines": list, "artists": hints.artists, "context": hints.context_artist });
    match call("songname_parse", &arg).map(serde_json::from_value::<Vec<Parsed>>) {
        Some(Ok(v)) if v.len() == list.len() => v,
        _ => list.iter().map(|l| unread(l)).collect(),
    }
}

/// When the rules cannot be asked: the line as a title, unsure.
fn unread(line: &str) -> Parsed {
    let title = line.trim().to_string();
    Parsed { placeholder: title.is_empty(), title, method: Some(Method::TitleOnly), ..Parsed::default() }
}

/// "Track 01", "Audio Track", "Unknown", digits: a title that says nothing
/// (organizer's junk.rs).
pub fn is_placeholder(title: &str) -> bool {
    call("songname_is_placeholder", &json!(title)).and_then(|v| v.as_bool()).unwrap_or_else(|| title.trim().is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeholders() {
        for t in ["", "01", "Track 01", "Audio Track", "unknown", "Без названия", "трек 3"] {
            assert!(is_placeholder(t), "{t}");
        }
        for t in ["1979", "Time", "Track Of My Tears"] {
            assert!(!is_placeholder(t), "{t}");
        }
    }

    #[test]
    fn many_lines_read_as_one_by_one() {
        let h = Hints::new(["Pink Floyd"]).with_context(Some("Кино"));
        let lines = ["Pink Floyd Time", "01. Группа крови.flac", "KAZKA - Плакала (Official Video)"];
        let many = parse_many(&lines, &h);
        assert_eq!(many.len(), 3);
        for (l, p) in lines.iter().zip(&many) {
            assert_eq!(&parse_with(l, &h), p);
        }
        assert_eq!(many[1].artist.as_deref(), Some("Кино"));
        assert_eq!(many[1].track, Some(1));
    }

    #[test]
    fn hints_know_with_and_without_the() {
        let h = Hints::new(["The Weeknd", "Кино", "x"]);
        assert!(h.knows("weeknd") && h.knows("КИНО") && !h.knows("x") && !h.knows("Muse"));
        assert!(!h.is_empty());
        assert!(Hints::new(["x", "!!"]).is_empty());
    }
}
