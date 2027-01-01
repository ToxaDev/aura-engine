//! The reading checked against a catalog: one search, every way of reading
//! the line scored against what came back, the best kept when it is close
//! enough. The catalog is the caller's (MusicBrainz, Last.fm, the library):
//! this crate holds no HTTP client.

use crate::split::Method;
use crate::{parse_with, Hints, Parsed};
use serde_json::{json, Value};

/// What is asked of a catalog. `free` is the whole cleaned line, for a
/// catalog's own fuzzy search; `artist`/`title` the best reading.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Query {
    pub artist: Option<String>,
    pub title: String,
    pub free: String,
}

/// One song a catalog offers.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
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

/// `line` read by rules and hints, then checked against `catalog` when the
/// reading is not sure (`always` checks every line). The catalog's spelling
/// replaces the rules'; version, feat. and remaster stay as read. Every
/// reading (as read, halves swapped, all of the line as one) is scored
/// against what came back by the rules (`songname_pick`); below 0.72 a song
/// is not taken.
pub fn resolve(line: &str, hints: &Hints, catalog: &dyn Catalog, always: bool) -> Parsed {
    let mut p = parse_with(line, hints);
    if p.placeholder || p.title.is_empty() || (!always && p.confidence >= 0.9) {
        return p;
    }
    let q = Query { artist: p.artist.clone(), title: p.title.clone(), free: p.query().replace(" - ", " ") };
    let Ok(mut found) = catalog.search(&q) else { return p };
    let candidates: Vec<Value> = found.iter().map(|c| json!({ "artist": c.artist, "title": c.title })).collect();
    let arg = json!({ "artist": p.artist, "title": p.title, "free": q.free, "candidates": candidates });
    let Some(pick) = crate::call("songname_pick", &arg) else { return p };
    let (Some(i), Some(s), Some(title)) = (pick["index"].as_u64(), pick["score"].as_f64(), pick["title"].as_str()) else { return p };
    let i = i as usize;
    if i < found.len() {
        let c = found.swap_remove(i);
        p.artist = Some(c.artist);
        p.title = title.to_string();
        p.id = c.id;
        p.method = Some(Method::Catalog);
        p.confidence = s as f32;
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(s: &str) -> Vec<String> {
        crate::fold(s).split(' ').filter(|w| !w.is_empty()).map(str::to_string).collect()
    }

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
