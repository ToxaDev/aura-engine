//! The sort plan: for each file its new place and tags, or why it stays.
//! Built from the lookups, shown to the user, carried out only on Apply.
//! Paths are relative to the music folder, `/` between parts.

use std::collections::{HashMap, HashSet};

use crate::matcher::{Choice, MAYBE, SURE};
use crate::names::{self, Fields, Layout};

#[derive(Clone, Debug)]
pub struct Item {
    pub path: String,
    pub duration: Option<f64>,
    pub choice: Option<Choice>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum State {
    /// Sure: applied with the rest.
    Ready,
    /// Worth a look: applied once the user picks or confirms.
    Check,
    /// Not known: stays where it is.
    Unknown,
    /// Its new place is taken by the same music: shown under Duplicates.
    Duplicate,
    /// Already where and as it should be.
    InPlace,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub from: String,
    pub to: Option<String>,
    pub state: State,
    pub choice: Option<Choice>,
    /// For a duplicate: the file that takes the place.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(default)]
    pub same_as: Option<String>,
}

fn ext(path: &str) -> &str {
    path.rsplit_once('.').map(|(_, e)| e).unwrap_or("")
}

fn folder(path: &str) -> &str {
    path.rsplit_once('/').map(|(d, _)| d).unwrap_or("")
}

/// A release group's share of a folder's files: what each file's choice
/// weighs (`matcher::choose` votes). `groups` = the groups each file could be on.
pub fn votes(groups: &[Vec<String>]) -> HashMap<String, f64> {
    let n = groups.len();
    let mut v: HashMap<String, f64> = HashMap::new();
    if n < 2 {
        return v;
    }
    for g in groups {
        for id in g {
            *v.entry(id.clone()).or_default() += 1.0 / n as f64;
        }
    }
    v
}

/// The plan. `taken` = every path that exists under the folder now (any
/// case): a new place on one of them that is not itself moving away is a
/// duplicate, never overwritten.
pub fn build(items: &[Item], layout: &Layout, taken: &HashSet<String>) -> Vec<Entry> {
    let low = |s: &str| s.to_lowercase();
    // Releases with more than one disc among the files.
    let mut discs: HashMap<&str, u32> = HashMap::new();
    for c in items.iter().filter_map(|i| i.choice.as_ref()) {
        let d = discs.entry(c.release.as_str()).or_default();
        *d = (*d).max(c.disc);
    }
    let moving: HashSet<String> = items.iter().filter(|i| i.choice.as_ref().is_some_and(|c| c.confidence >= MAYBE)).map(|i| low(&i.path)).collect();
    let mut claimed: HashMap<String, String> = HashMap::new();
    let mut out = Vec::with_capacity(items.len());
    // Surest first, so a doubtful copy never pushes out a sure one.
    let mut order: Vec<&Item> = items.iter().collect();
    order.sort_by(|a, b| {
        let ca = a.choice.as_ref().map_or(0.0, |c| c.confidence);
        let cb = b.choice.as_ref().map_or(0.0, |c| c.confidence);
        cb.total_cmp(&ca).then_with(|| a.path.cmp(&b.path))
    });
    for it in order {
        let Some(c) = it.choice.as_ref().filter(|c| c.confidence >= MAYBE) else {
            out.push(Entry { from: it.path.clone(), to: None, state: State::Unknown, choice: it.choice.clone(), same_as: None });
            continue;
        };
        let template = match c.kind.as_str() {
            "Single" => &layout.single,
            "Compilation" | "DJ-mix" => &layout.compilation,
            _ => &layout.album,
        };
        let f = Fields {
            artist: &c.artist,
            album_artist: &c.album_artist,
            album: &c.album,
            title: &c.title,
            year: c.year,
            track: c.track,
            disc: c.disc,
            discs: discs.get(c.release.as_str()).copied().unwrap_or(1) > 1,
        };
        let to = names::render(template, &f, ext(&it.path));
        let key = low(&to);
        let mut state = if c.confidence >= SURE { State::Ready } else { State::Check };
        let mut same_as = None;
        if key == low(&it.path) {
            state = State::InPlace;
        } else if let Some(first) = claimed.get(&key) {
            state = State::Duplicate;
            same_as = Some(first.clone());
        } else if taken.contains(&key) && !moving.contains(&key) {
            state = State::Duplicate;
            same_as = Some(to.clone());
        }
        if state != State::Duplicate {
            claimed.insert(key, it.path.clone());
        }
        out.push(Entry { from: it.path.clone(), to: Some(to), state, choice: Some(c.clone()), same_as });
    }
    out.sort_by(|a, b| a.from.cmp(&b.from));
    out
}

/// Folders a plan leaves with no music (to offer removing once empty of all).
pub fn emptied(entries: &[Entry], files_in: impl Fn(&str) -> usize) -> Vec<String> {
    let mut gone: HashMap<&str, usize> = HashMap::new();
    for e in entries.iter().filter(|e| e.to.is_some() && matches!(e.state, State::Ready)) {
        *gone.entry(folder(&e.from)).or_default() += 1;
    }
    let mut v: Vec<String> = gone.into_iter().filter(|(d, n)| !d.is_empty() && files_in(d) == *n).map(|(d, _)| d.to_string()).collect();
    v.sort();
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn choice(title: &str, track: u32, conf: f64) -> Choice {
        Choice {
            recording: format!("rec-{title}"),
            release: "rel".into(),
            release_group: "rg".into(),
            kind: "Album".into(),
            title: title.into(),
            artist: "Pink Floyd".into(),
            album: "The Dark Side of the Moon".into(),
            album_artist: "Pink Floyd".into(),
            year: Some(1973),
            track,
            tracks: 10,
            disc: 1,
            confidence: conf,
            others: vec![],
        }
    }

    #[test]
    fn sure_doubtful_unknown_and_copies() {
        let items = vec![
            Item { path: "Downloads/track03.mp3".into(), duration: Some(413.0), choice: Some(choice("Time", 4, 0.98)) },
            Item { path: "Downloads/New Folder/04 Time.mp3".into(), duration: Some(413.0), choice: Some(choice("Time", 4, 0.93)) },
            Item { path: "Downloads/money.flac".into(), duration: Some(382.0), choice: Some(choice("Money", 6, 0.75)) },
            Item { path: "Downloads/noise.wav".into(), duration: Some(60.0), choice: None },
            Item { path: "Pink Floyd/1973 - The Dark Side of the Moon/05. The Great Gig in the Sky.flac".into(), duration: None, choice: Some(choice("The Great Gig in the Sky", 5, 0.99)) },
            Item { path: "Downloads/speak.flac".into(), duration: None, choice: Some(choice("Speak to Me", 1, 0.97)) },
        ];
        let taken: HashSet<String> = ["pink floyd/1973 - the dark side of the moon/01. speak to me.flac".to_string()]
            .into_iter()
            .chain(items.iter().map(|i| i.path.to_lowercase()))
            .collect();
        let p = build(&items, &Layout::default(), &taken);
        let by = |f: &str| p.iter().find(|e| e.from == f).unwrap();
        assert_eq!(by("Downloads/track03.mp3").state, State::Ready);
        assert_eq!(by("Downloads/track03.mp3").to.as_deref(), Some("Pink Floyd/1973 - The Dark Side of the Moon/04. Time.mp3"));
        // The less sure copy of the same track loses the place.
        assert_eq!(by("Downloads/New Folder/04 Time.mp3").state, State::Duplicate);
        assert_eq!(by("Downloads/New Folder/04 Time.mp3").same_as.as_deref(), Some("Downloads/track03.mp3"));
        assert_eq!(by("Downloads/money.flac").state, State::Check);
        assert_eq!(by("Downloads/noise.wav").state, State::Unknown);
        assert!(by("Downloads/noise.wav").to.is_none());
        assert_eq!(by("Pink Floyd/1973 - The Dark Side of the Moon/05. The Great Gig in the Sky.flac").state, State::InPlace);
        // A file already at the place (not moving) is never overwritten.
        assert_eq!(by("Downloads/speak.flac").state, State::Duplicate);
    }

    #[test]
    fn folder_votes() {
        let v = votes(&[vec!["a".into(), "b".into()], vec!["a".into()], vec!["c".into()]]);
        assert!((v["a"] - 2.0 / 3.0).abs() < 1e-9);
        assert!(votes(&[vec!["a".into()]]).is_empty());
    }

    #[test]
    fn emptied_folders() {
        let items = vec![
            Item { path: "Old/a.mp3".into(), duration: None, choice: Some(choice("A", 1, 0.99)) },
            Item { path: "Mixed/b.mp3".into(), duration: None, choice: Some(choice("B", 2, 0.99)) },
        ];
        let p = build(&items, &Layout::default(), &HashSet::new());
        assert_eq!(emptied(&p, |d| if d == "Old" { 1 } else { 5 }), vec!["Old".to_string()]);
    }
}
