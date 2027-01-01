//! The sort plan: for each file its new place and tags, or why it stays.
//! Built from the lookups, shown to the user, carried out only on Apply.
//! Paths are relative to the music folder, `/` between parts. The rules are
//! the interface's `rules/20-organizer.js` (`organizer_plan`,
//! `organizer_settle`); here they are called.

use std::collections::{HashMap, HashSet};

use serde_json::json;

use crate::matcher::Choice;
use crate::musicbrainz::Recording;
use crate::names::Layout;
use crate::rules;

#[derive(Clone, Debug, serde::Serialize)]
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

/// A release group's share of a folder's files: what each file's choice
/// weighs (`matcher::choose` votes). `groups` = the groups each file could be on.
pub fn votes(groups: &[Vec<String>]) -> HashMap<String, f64> {
    rules::call("organizer_votes", json!(groups)).unwrap_or_default()
}

fn sorted(taken: &HashSet<String>) -> Vec<&String> {
    let mut t: Vec<&String> = taken.iter().collect();
    t.sort();
    t
}

/// When the rules cannot say: every file stays where it is.
fn unknown<'a>(items: impl Iterator<Item = (&'a str, Option<Choice>)>) -> Vec<Entry> {
    let mut v: Vec<Entry> = items.map(|(p, c)| Entry { from: p.to_string(), to: None, state: State::Unknown, choice: c, same_as: None }).collect();
    v.sort_by(|a, b| a.from.cmp(&b.from));
    v
}

/// The plan. `taken` = every path that exists under the folder now (any
/// case): a new place on one of them that is not itself moving away is a
/// duplicate, never overwritten.
pub fn build(items: &[Item], layout: &Layout, taken: &HashSet<String>) -> Vec<Entry> {
    rules::call("organizer_plan", json!({ "items": items, "layout": layout, "taken": sorted(taken) }))
        .unwrap_or_else(|| unknown(items.iter().map(|i| (i.path.as_str(), i.choice.clone()))))
}

/// One folder's plan at once (one call of the rules): each file's release
/// groups, the folder's votes, each file's choice, the entries. `files` =
/// (path, duration, the recordings it could be with how sure each is).
pub fn settle(files: &[(String, Option<f64>, &[(Recording, f64)])], layout: &Layout, taken: &HashSet<String>) -> Vec<Entry> {
    let list: Vec<_> = files.iter().map(|(p, d, c)| json!({ "path": p, "duration": d, "cands": c })).collect();
    rules::call("organizer_settle", json!({ "files": list, "layout": layout, "taken": sorted(taken) }))
        .unwrap_or_else(|| unknown(files.iter().map(|(p, _, _)| (p.as_str(), None))))
}

/// Folders a plan leaves with no music (to offer removing once empty of all).
pub fn emptied(entries: &[Entry], files_in: impl Fn(&str) -> usize) -> Vec<String> {
    let gone: Vec<(String, usize)> = rules::call("organizer_emptied", json!(entries)).unwrap_or_default();
    let mut v: Vec<String> = gone.into_iter().filter(|(d, n)| !d.is_empty() && files_in(d) == *n).map(|(d, _)| d).collect();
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
    fn one_folder_settles_in_one_call() {
        let rec = crate::musicbrainz::parse_recording(include_bytes!("../tests/fixtures/mb-get-lucky-album.json")).unwrap();
        let cands = vec![(rec, 0.96)];
        let files = vec![("Downloads/get lucky.flac".to_string(), Some(369.4), cands.as_slice()), ("Downloads/noise.wav".to_string(), None, &[][..])];
        let p = settle(&files, &Layout::default(), &HashSet::new());
        assert_eq!(p[0].state, State::Ready);
        assert_eq!(p[0].to.as_deref(), Some("Daft Punk/2013 - Random Access Memories/08. Get Lucky.flac"));
        assert_eq!(p[1].state, State::Unknown);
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
