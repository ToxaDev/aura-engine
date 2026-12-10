//! Any line of text to a song's artist and title, the junk taken off.
//!
//! In: a file name, a YouTube title, a share text, a hand-typed query, a tag
//! full of site names. Out: [`Parsed`]: artist, title, featured artists, the
//! version ("Live", "Remix": another recording, kept apart), the remaster
//! note and year (same recording), how sure the reading is, and what was
//! thrown away.
//!
//! Three layers, each optional past the first:
//! 1. [`parse`]: rules only, no network, microseconds. Junk words, sites,
//!    brackets, track numbers, separators, page-title shapes.
//! 2. [`parse_with`]: the same, with [`Hints`]: the artists the library
//!    already has. "Pink Floyd Time" splits; "Time - Pink Floyd" turns round.
//! 3. [`resolve`]: the reading checked against a music catalog the caller
//!    plugs in ([`Catalog`]: MusicBrainz, Last.fm, the library itself), which
//!    gives the canonical spelling and settles what the rules could not.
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

use std::collections::HashSet;

/// A line read as a song.
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize), serde(rename_all = "camelCase"))]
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
    artists: HashSet<String>,
    longest: usize,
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
        let f = fold(artist);
        if f.chars().count() >= 2 {
            self.longest = self.longest.max(f.split(' ').count());
            self.artists.insert(f);
        }
    }

    pub fn with_context(mut self, artist: Option<&str>) -> Self {
        self.context_artist = artist.map(str::to_string).filter(|a| !a.trim().is_empty());
        self
    }

    pub fn is_empty(&self) -> bool {
        self.artists.is_empty()
    }

    pub fn knows(&self, name: &str) -> bool {
        let f = fold(name);
        !f.is_empty() && (self.artists.contains(&f) || f.strip_prefix("the ").is_some_and(|g| self.artists.contains(g)) || self.artists.contains(&format!("the {f}")))
    }

    /// The longest known artist the line starts with, and the rest.
    pub(crate) fn prefix(&self, line: &str) -> Option<(String, String)> {
        let w: Vec<&str> = line.split_whitespace().collect();
        (1..w.len().min(self.longest + 1)).rev().find(|&k| self.knows(&w[..k].join(" "))).map(|k| (w[..k].join(" "), w[k..].join(" ")))
    }

    /// The longest known artist the line ends with, and the rest.
    pub(crate) fn suffix(&self, line: &str) -> Option<(String, String)> {
        let w: Vec<&str> = line.split_whitespace().collect();
        let n = w.len();
        (1..n.min(self.longest + 1)).rev().find(|&k| self.knows(&w[n - k..].join(" "))).map(|k| (w[n - k..].join(" "), w[..n - k].join(" ")))
    }
}

/// `line` read with rules only.
pub fn parse(line: &str) -> Parsed {
    parse_with(line, &Hints::default())
}

/// `line` read with rules and what the library knows.
pub fn parse_with(line: &str, hints: &Hints) -> Parsed {
    // A page title or share text is read before its junk goes: its shape is the hint.
    let (c, s) = match split::template(&clean::prep(line)) {
        Some((a, t)) => {
            let c = clean(&t);
            let a = clean(&a).text;
            let s = split::finish(Some(a), c.text.clone(), Method::Template);
            (c, s)
        }
        None => {
            let c = clean(line);
            let s = split::split(&c.text, hints);
            (c, s)
        }
    };
    let mut p = Parsed {
        artist: s.artist,
        title: s.title,
        featuring: c.featuring,
        version: c.version,
        remaster: c.remaster,
        year: c.year,
        track: c.track,
        method: Some(s.method),
        confidence: 0.0,
        placeholder: false,
        dropped: c.dropped,
        id: None,
    };
    for f in s.featuring {
        if !p.featuring.iter().any(|g| fold(g) == fold(&f)) {
            p.featuring.push(f);
        }
    }
    // The artist said again at the end: "Linkin Park - Numb - Linkin Park".
    if let Some(a) = &p.artist {
        if let Some((t, tail)) = p.title.rsplit_once(" - ") {
            if fold(tail) == fold(a) {
                p.title = t.trim().to_string();
            }
        }
    }
    // "Artist - Artist - Title" or the title holding only the artist again.
    if p.title.is_empty() {
        if let Some(a) = p.artist.take() {
            p.title = a;
            p.method = Some(Method::TitleOnly);
        }
    }
    // The library says the halves are the other way round.
    if let (Some(a), Some(m)) = (&p.artist, p.method) {
        if m == Method::Separator && !hints.is_empty() && !hints.knows(a) && hints.knows(&p.title) {
            let a = a.clone();
            p.artist = Some(std::mem::replace(&mut p.title, a));
            p.method = Some(Method::Library);
        }
    }
    if p.artist.is_none() {
        if let Some(a) = &hints.context_artist {
            p.artist = Some(a.clone());
            p.method = Some(Method::Library);
        }
    }
    p.placeholder = is_placeholder(&p.title);
    p.confidence = confidence(&p, hints);
    p
}

fn confidence(p: &Parsed, hints: &Hints) -> f32 {
    if p.placeholder || p.title.is_empty() {
        return 0.0;
    }
    let mut c: f32 = match p.method {
        Some(Method::Template) | Some(Method::Catalog) => 0.95,
        Some(Method::Library) => 0.9,
        Some(Method::Separator) => 0.8,
        Some(Method::Quotes) => 0.75,
        Some(Method::By) => 0.65,
        Some(Method::TitleOnly) | None => 0.4,
    };
    if let Some(a) = &p.artist {
        if hints.knows(a) {
            c = c.max(0.9);
        }
        // An "artist" of many words is more likely a title or a sentence.
        if a.split_whitespace().count() > 5 {
            c -= 0.25;
        }
    }
    if p.title.split_whitespace().count() > 12 {
        c -= 0.25;
    }
    // Junk that got through: digits only, a lone letter.
    if p.title.chars().filter(|c| c.is_alphabetic()).count() < 2 && !p.title.chars().any(|c| c.is_ascii_digit()) {
        c -= 0.3;
    }
    c.clamp(0.0, 1.0)
}

/// "Track 01", "Audio Track", "Unknown", digits: a title that says nothing
/// (organizer's junk.rs).
pub fn is_placeholder(title: &str) -> bool {
    let t = title.trim().to_lowercase();
    if t.is_empty() || t.chars().all(|c| c.is_ascii_digit() || c.is_whitespace() || c == '-' || c == '.') {
        return !t.is_empty() && t.len() < 4 || t.is_empty();
    }
    let stripped = t.trim_end_matches(|c: char| c.is_ascii_digit() || c.is_whitespace() || c == '#' || c == '.');
    matches!(stripped, "track" | "audio track" | "audiotrack" | "unknown" | "untitled" | "трек" | "дорожка" | "неизвестен" | "без названия" | "unknown title" | "new recording" | "аудио" | "audio")
}
