//! The reading checked against a catalog: one search, every way of reading
//! the line scored against what came back, the best kept when it is close
//! enough. The catalog is the caller's (MusicBrainz, Last.fm, the library):
//! this crate holds no HTTP client.

use crate::fold::{similarity, words};
use crate::split::Method;
use crate::{parse_with, Hints, Parsed};

/// What is asked of a catalog. `free` is the whole cleaned line, for a
/// catalog's own fuzzy search; `artist`/`title` the best reading.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize), serde(rename_all = "camelCase"))]
pub struct Query {
    pub artist: Option<String>,
    pub title: String,
    pub free: String,
}

/// One song a catalog offers.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize), serde(rename_all = "camelCase"))]
pub struct Candidate {
    pub artist: String,
    pub title: String,
    /// The catalog's ID (a MusicBrainz recording MBID, ...).
    pub id: Option<String>,
}

pub trait Catalog {
    /// Songs that may be the one asked for, best first. An error leaves the
    /// rules' reading as it is.
    fn search(&self, q: &Query) -> Result<Vec<Candidate>, String>;
}

/// Below this a catalog's song is not taken.
const ENOUGH: f32 = 0.72;

/// `line` read by rules and hints, then checked against `catalog` when the
/// reading is not sure (`always` checks every line). The catalog's spelling
/// replaces the rules'; version, feat. and remaster stay as read.
pub fn resolve(line: &str, hints: &Hints, catalog: &dyn Catalog, always: bool) -> Parsed {
    let mut p = parse_with(line, hints);
    if p.placeholder || p.title.is_empty() || (!always && p.confidence >= 0.9) {
        return p;
    }
    let q = Query { artist: p.artist.clone(), title: p.title.clone(), free: p.query().replace(" - ", " ") };
    let Ok(found) = catalog.search(&q) else { return p };
    let line_words = words(&q.free);
    let best = found
        .into_iter()
        .enumerate()
        .map(|(i, c)| {
            let s = score(&p, &c, &line_words) - i as f32 * 0.005;
            (s, c)
        })
        .max_by(|a, b| a.0.total_cmp(&b.0));
    if let Some((s, c)) = best {
        if s >= ENOUGH {
            p.artist = Some(c.artist);
            p.title = c.title;
            p.id = c.id;
            p.method = Some(Method::Catalog);
            p.confidence = s.min(0.99);
            // The catalog's title may carry the version the rules took off.
            let t = crate::clean::clean(&p.title);
            if !t.text.is_empty() {
                p.title = t.text;
            }
        }
    }
    p
}

/// How well a catalog's song fits the line, every reading tried: as read,
/// halves swapped, or all of the line as one (artist and title anywhere in it).
fn score(p: &Parsed, c: &Candidate, line: &[String]) -> f32 {
    let (ca, ct) = (crate::clean::clean(&c.artist).text, crate::clean::clean(&c.title).text);
    let mut best = 0.0f32;
    if let Some(a) = &p.artist {
        best = best.max(0.45 * similarity(a, &ca) + 0.55 * similarity(&p.title, &ct));
        best = best.max(0.45 * similarity(&p.title, &ca) + 0.55 * similarity(a, &ct) - 0.03);
    } else {
        // Only a title: the catalog's artist must be in the line too, or the title alone must fit well.
        let ts = similarity(&p.title, &ct);
        best = best.max(ts * 0.8);
    }
    // All of the line: every word of the candidate's artist and title found in it.
    let cw: Vec<String> = words(&format!("{ca} {ct}"));
    if !cw.is_empty() && !line.is_empty() {
        let hit = cw.iter().filter(|w| line.contains(w)).count() as f32 / cw.len() as f32;
        let cover = line.iter().filter(|w| cw.contains(w)).count() as f32 / line.len() as f32;
        best = best.max(0.6 * hit + 0.4 * cover - 0.02);
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake(Vec<(&'static str, &'static str)>);
    impl Catalog for Fake {
        fn search(&self, q: &Query) -> Result<Vec<Candidate>, String> {
            let qw = words(&q.free);
            Ok(self
                .0
                .iter()
                .filter(|(a, t)| words(&format!("{a} {t}")).iter().any(|w| qw.contains(w)))
                .map(|(a, t)| Candidate { artist: a.to_string(), title: t.to_string(), id: Some(format!("{a}/{t}")) })
                .collect())
        }
    }

    fn cat() -> Fake {
        Fake(vec![("The Weeknd", "Blinding Lights"), ("KAZKA", "Плакала"), ("Pink Floyd", "Time"), ("Кино", "Группа крови"), ("Daft Punk", "Get Lucky")])
    }

    #[test]
    fn catalog_spelling_wins() {
        let p = resolve("blinding lights the weeknd", &Hints::default(), &cat(), false);
        assert_eq!((p.artist.as_deref(), p.title.as_str()), (Some("The Weeknd"), "Blinding Lights"));
        assert_eq!(p.method, Some(Method::Catalog));
    }

    #[test]
    fn swapped_halves() {
        let p = resolve("Плакала - Kazka", &Hints::default(), &cat(), true);
        assert_eq!((p.artist.as_deref(), p.title.as_str()), (Some("KAZKA"), "Плакала"));
    }

    #[test]
    fn typos() {
        let p = resolve("kino - gruppa krovi", &Hints::default(), &cat(), true);
        // Latin for Cyrillic is not matched: the rules' reading stays.
        assert_eq!(p.artist.as_deref(), Some("kino"));
        let p = resolve("Pink Floid - Time (Official Video)", &Hints::default(), &cat(), true);
        assert_eq!(p.artist.as_deref(), Some("Pink Floyd"));
    }

    #[test]
    fn nothing_close_keeps_the_rules() {
        let p = resolve("Unknown Band - Some Song", &Hints::default(), &cat(), true);
        assert_eq!((p.artist.as_deref(), p.title.as_str()), (Some("Unknown Band"), "Some Song"));
        assert_eq!(p.method, Some(Method::Separator));
    }
}
