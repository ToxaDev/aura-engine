//! Copies of one track in the library, found when the index is grouped. The
//! rules (what is a copy, which copy is the main one, which albums fold into
//! one card) are JavaScript (`rules/30-library.js`: `library_dupe_sets`,
//! `library_dupes`); here the tracks' facts go in, in one call per grouping,
//! and the answer is kept:
//!
//! 1. An exact copy: the same name, kind of file, rate, bits, channels and
//!    size, a length within half a second.
//! 2. The same audio with other tags: FLAC files of one STREAMINFO MD5.
//! 3. Another version: the same name, another kind of file or rate. Not a
//!    copy: never hidden, only told on the Duplicates page.
//!
//! Of each group of copies one is the main copy: shown, played and kept. The
//! others are hidden from the lists while the listener keeps them hidden.
//! An album all of whose tracks are copies of another album's is folded into
//! that album's card.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::{json, Value};

use super::index::{format_tag, Album, Track};
use super::rule;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Every file the same, to the byte.
    Exact,
    /// The same audio, other tags (FLAC MD5).
    Audio,
}

#[derive(Clone, Debug)]
pub struct Group {
    /// Indices into the tracks, the main copy among them.
    pub members: Vec<usize>,
    pub main: usize,
    pub kind: Kind,
}

/// Albums folded into one: `main` is shown, `copies` are copies of it.
#[derive(Clone, Debug)]
pub struct Twin {
    pub main: usize,
    pub copies: Vec<usize>,
    pub exact: bool,
}

#[derive(Default, Clone, Debug)]
pub struct Dupes {
    pub groups: Vec<Group>,
    /// Track → its group.
    pub group_of: HashMap<usize, usize>,
    /// Per track: a copy that is not the main one.
    pub hidden: Vec<bool>,
    /// Other versions of one song (information only).
    pub versions: Vec<Vec<usize>>,
    pub twins: Vec<Twin>,
    /// Album → its twin entry (as the main album or as a copy).
    pub album_twin: HashMap<usize, usize>,
    /// Converted versions beside each copy (`… [AE · …]`), by track.
    pub conversions: HashMap<usize, usize>,
    /// Per track: its exact class (exact copies share it).
    pub exact_class: Vec<usize>,
}

fn stem(path: &str) -> String {
    Path::new(path).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default()
}

pub fn ext(path: &str) -> String {
    Path::new(path).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}

/// How many converted versions (`<stem> [AE · …]`) are beside `path`.
pub fn conversions_beside(path: &str) -> usize {
    let p = Path::new(path);
    let (Some(dir), Some(st)) = (p.parent(), p.file_stem()) else { return 0 };
    let head = format!("{} [AE \u{b7} ", st.to_string_lossy());
    let Ok(rd) = std::fs::read_dir(dir) else { return 0 };
    rd.flatten()
        .filter(|e| {
            let n = e.file_name().to_string_lossy().to_string();
            n.starts_with(&head) && super::conversions::is_render_name(&n)
        })
        .count()
}

/// Inside `root` (a whole component prefix, any case on Windows).
pub fn under(path: &str, root: &Path) -> bool {
    let r = root.display().to_string();
    let r = r.trim_end_matches(['\\', '/']);
    if r.is_empty() {
        return false;
    }
    let (p, r) = if cfg!(windows) { (path.to_lowercase(), r.to_lowercase()) } else { (path.to_string(), r.to_string()) };
    p.len() > r.len() && p.starts_with(&r) && p[r.len()..].starts_with(['\\', '/'])
}

/// A track's facts for the rules (see `rules/30-library.js`).
fn facts(t: &Track) -> Value {
    json!({
        "s": stem(&t.path), "ti": t.tags.title, "ar": t.tags.artist, "e": ext(&t.path),
        "r": t.tags.sample_rate, "b": t.tags.bits, "c": t.tags.channels, "z": t.size,
        "d": t.tags.duration_s, "m": t.tags.md5.as_deref().unwrap_or(""),
    })
}

#[derive(Deserialize)]
struct Sets {
    sets: Vec<Vec<usize>>,
    ek: Vec<usize>,
}

#[derive(Deserialize)]
struct GroupJs {
    m: Vec<usize>,
    main: usize,
    exact: bool,
}

#[derive(Deserialize)]
struct TwinJs {
    main: usize,
    copies: Vec<usize>,
    exact: bool,
}

#[derive(Deserialize)]
struct Found {
    groups: Vec<GroupJs>,
    twins: Vec<TwinJs>,
    versions: Vec<Vec<usize>>,
}

/// The copies in `tracks` (grouped into `albums`; `album_of` = track → album).
/// `roots[0]` is the preferred folder. Without the rules' answer, no copies.
pub fn find(tracks: &[Track], albums: &[Album], album_of: &[usize], roots: &[PathBuf]) -> Dupes {
    let n = tracks.len();
    let none = || Dupes { hidden: vec![false; n], exact_class: (0..n).collect(), ..Default::default() };
    if n == 0 {
        return none();
    }
    // 1–2: the sets of copies.
    let mut arg = json!({ "t": tracks.iter().map(facts).collect::<Vec<_>>() });
    let Some(Sets { sets, ek }) = rule::call("library_dupe_sets", &arg).and_then(|v| serde_json::from_value(v).ok()) else { return none() };
    if ek.len() != n || ek.iter().any(|&k| k >= n) || sets.iter().flatten().any(|&i| i >= n) {
        return none();
    }
    // Our conversions beside the copies (read from the disk, the copies only).
    let mut conv = HashMap::new();
    for &i in sets.iter().flatten() {
        let c = conversions_beside(&tracks[i].path);
        if c > 0 {
            conv.insert(i, c);
        }
    }
    let prefer = roots.first().map(PathBuf::as_path);
    if let Some(ts) = arg["t"].as_array_mut() {
        for (i, (v, t)) in ts.iter_mut().zip(tracks).enumerate() {
            v["dsd"] = json!(t.tags.dsd);
            v["added"] = json!(t.added);
            v["path"] = json!(t.path);
            v["pl"] = json!(t.path.len());
            v["pref"] = json!(prefer.is_some_and(|r| under(&t.path, r)));
            v["conv"] = json!(conv.get(&i).copied().unwrap_or(0));
            v["al"] = json!(album_of[i]);
        }
    }
    arg["ek"] = json!(ek);
    arg["sets"] = json!(sets);
    arg["albums"] = Value::Array(
        albums
            .iter()
            .map(|al| {
                let p = prefer.is_some_and(|r| under(&al.folder, r) || Path::new(&al.folder) == r);
                json!({ "n": al.tracks.len(), "cover": al.cover.is_some(), "added": al.added, "fl": al.folder.len(), "pref": p })
            })
            .collect(),
    );
    let Some(f) = rule::call("library_dupes", &arg).and_then(|v| serde_json::from_value::<Found>(v).ok()) else { return none() };
    let ok = f.groups.iter().all(|g| g.m.len() > 1 && g.m.iter().all(|&i| i < n) && g.m.contains(&g.main))
        && f.twins.iter().all(|t| t.main < albums.len() && t.copies.iter().all(|&a| a < albums.len()))
        && f.versions.iter().flatten().all(|&i| i < n);
    if !ok {
        return none();
    }
    let groups: Vec<Group> =
        f.groups.into_iter().map(|g| Group { members: g.m, main: g.main, kind: if g.exact { Kind::Exact } else { Kind::Audio } }).collect();
    let mut group_of = HashMap::new();
    let mut hidden = vec![false; n];
    for (k, g) in groups.iter().enumerate() {
        for &m in &g.members {
            group_of.insert(m, k);
            hidden[m] = m != g.main;
        }
    }
    let twins: Vec<Twin> = f.twins.into_iter().map(|t| Twin { main: t.main, copies: t.copies, exact: t.exact }).collect();
    let mut album_twin = HashMap::new();
    for (k, t) in twins.iter().enumerate() {
        album_twin.insert(t.main, k);
        for &a in &t.copies {
            album_twin.insert(a, k);
        }
    }
    Dupes { groups, group_of, hidden, versions: f.versions, twins, album_twin, conversions: conv, exact_class: ek }
}

impl Dupes {
    /// Tracks hidden as copies.
    pub fn hidden_count(&self) -> usize {
        self.hidden.iter().filter(|h| **h).count()
    }

    /// An album folded into another one's card.
    pub fn album_hidden(&self, a: usize) -> bool {
        self.album_twin.get(&a).is_some_and(|&k| self.twins[k].main != a)
    }

    /// The other copies of track `i`, paths.
    pub fn copies_of(&self, tracks: &[Track], i: usize) -> Vec<String> {
        self.group_of
            .get(&i)
            .map(|&g| self.groups[g].members.iter().filter(|&&m| m != i).map(|&m| tracks[m].path.clone()).collect())
            .unwrap_or_default()
    }
}

fn member_json(d: &Dupes, tracks: &[Track], albums: &[Album], album_of: &[usize], i: usize) -> Value {
    let conv = &d.conversions;
    let t = &tracks[i];
    let al = &albums[album_of[i]];
    json!({
        "path": t.path, "size": t.size, "mtime": t.mtime, "added": t.added,
        "tag": format_tag(&t.tags, &t.path), "ext": ext(&t.path),
        "rate": t.tags.sample_rate, "bits": t.tags.bits, "channels": t.tags.channels, "dsd": t.tags.dsd,
        "durationS": t.tags.duration_s, "conversions": conv.get(&i).copied().unwrap_or(0),
        "albumTracks": al.tracks.len(), "cover": al.cover.is_some(), "album": al.id,
        // Exact copies of each other share this (and a length within 0.5 s).
        "ek": super::index::short_hash(&d.exact_class.get(i).copied().unwrap_or(i).to_string()),
    })
}

/// The Duplicates page: the groups, the folded albums and the other versions
/// with at least one file inside `scope` (all of them without one).
pub fn page(d: &Dupes, tracks: &[Track], albums: &[Album], album_of: &[usize], scope: Option<&Path>) -> Value {
    let inside = |i: usize| scope.is_none_or(|s| under(&tracks[i].path, s));
    let mj = |i: usize| member_json(d, tracks, albums, album_of, i);
    let head = |i: usize| {
        let t = &tracks[i];
        json!({ "title": t.tags.title, "artist": t.tags.artist, "album": t.tags.album, "durationS": t.tags.duration_s })
    };
    // Twin rows: the copy album has two tracks or more (a single folded into
    // its album reads better as a group of its own).
    let mut twins = Vec::new();
    let mut twin_of_album: HashMap<usize, usize> = HashMap::new();
    for t in &d.twins {
        let copies: Vec<usize> = t.copies.iter().copied().filter(|&a| albums[a].tracks.len() > 1).collect();
        let all: Vec<usize> = std::iter::once(t.main).chain(copies.iter().copied()).collect();
        if copies.is_empty() || !all.iter().any(|&a| albums[a].tracks.iter().any(|&i| inside(i))) {
            continue;
        }
        let k = twins.len();
        for &a in &all {
            twin_of_album.insert(a, k);
        }
        let folders: Vec<Value> = all
            .iter()
            .map(|&a| {
                let al = &albums[a];
                let size: u64 = al.tracks.iter().map(|&i| tracks[i].size).sum();
                json!({
                    "folder": al.folder, "album": al.id, "tag": al.tag, "added": al.tracks.iter().map(|&i| tracks[i].added).min().unwrap_or(0),
                    "size": size, "tracks": al.tracks.len(),
                    "conversions": al.tracks.iter().map(|i| d.conversions.get(i).copied().unwrap_or(0)).sum::<usize>(),
                    "paths": al.tracks.iter().map(|&i| tracks[i].path.clone()).collect::<Vec<_>>(),
                    "rate": al.tracks.first().map(|&i| tracks[i].tags.sample_rate).unwrap_or(0),
                    "bits": al.tracks.first().map(|&i| tracks[i].tags.bits).unwrap_or(0),
                })
            })
            .collect();
        let m = &albums[t.main];
        twins.push(json!({
            "kind": if t.exact { "exact" } else { "audio" }, "title": m.title, "artist": m.artist,
            "tracks": m.tracks.len(), "main": 0, "folders": folders,
        }));
    }
    let mut groups = Vec::new();
    for g in &d.groups {
        if !g.members.iter().any(|&i| inside(i)) {
            continue;
        }
        let mut members = g.members.clone();
        members.sort_by_key(|&m| (m != g.main, tracks[m].path.to_lowercase()));
        // In a twin row when every member's album is in that row.
        let twin = {
            let ks: HashSet<Option<&usize>> = members.iter().map(|&m| twin_of_album.get(&album_of[m])).collect();
            match ks.into_iter().collect::<Vec<_>>()[..] {
                [Some(&k)] => Some(k),
                _ => None,
            }
        };
        let mut v = head(g.main);
        v["kind"] = json!(if g.kind == Kind::Exact { "exact" } else { "audio" });
        v["main"] = json!(0);
        v["twin"] = json!(twin);
        v["members"] = Value::Array(members.iter().map(|&m| mj(m)).collect());
        groups.push(v);
    }
    let mut versions = Vec::new();
    for run in &d.versions {
        if !run.iter().any(|&i| inside(i)) {
            continue;
        }
        let mut v = head(run[0]);
        v["kind"] = json!("versions");
        v["main"] = Value::Null;
        v["members"] = Value::Array(run.iter().map(|&m| mj(m)).collect());
        versions.push(v);
    }
    json!({ "groups": groups, "twins": twins, "versions": versions })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::tags::Tags;

    #[test]
    fn a_track_number_is_not_part_of_the_name() {
        let strip = |s: &str| aura_rules::call("library_strip_number", &json!({ "s": s })).unwrap();
        assert_eq!(strip("01 - Numb"), "Numb");
        assert_eq!(strip("01. Numb"), "Numb");
        assert_eq!(strip("13 Numb"), "Numb");
        assert_eq!(strip("1979"), "1979");
        assert_eq!(strip("1979 Remaster"), "1979 Remaster");
        assert_eq!(strip("7"), "7");
        assert_eq!(strip("Numb"), "Numb");
        let t = |path: &str, title: &str| Track {
            path: path.into(), size: 1, mtime: 0, added: 0, id: String::new(),
            tags: Tags { title: title.into(), ..Default::default() },
        };
        let name_key = |t: &Track| aura_rules::call("library_name_key", &facts(t)).unwrap();
        assert_eq!(name_key(&t("E:/a/01 - Numb.flac", "01 - Numb")), name_key(&t("C:/b/13 Numb.flac", "13 Numb")));
        assert_eq!(name_key(&t("E:/a/x.flac", "Numb  ")), name_key(&t("C:/b/y.flac", "numb")), "tags: case and spaces");
    }

    #[test]
    fn under_a_folder_means_a_whole_name() {
        assert!(under("E:\\MUSIC\\a.flac", Path::new("E:\\MUSIC")));
        assert!(under("E:\\MUSIC\\a.flac", Path::new("E:\\MUSIC\\")));
        assert!(!under("E:\\MUSIC2\\a.flac", Path::new("E:\\MUSIC")));
        assert!(!under("E:\\MUSIC", Path::new("E:\\MUSIC")));
    }
}
