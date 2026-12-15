//! Who a track is, wherever its file lies and whatever it is called.
//!
//! Every track of the index has an id of its own that outlives its path: a
//! file renamed or moved (by hand, by the Organizer), or put in another's
//! place in another format (Upgrade, MP3 → FLAC), keeps the id of the track
//! it was, and what hangs on the track (its plays, its rows in playlists)
//! follows it to the new path. A scan tells which paths came and went; the
//! cheap signs (the same size and time, the same tags and length) join most
//! of them at once, and the sound's own fingerprint the rest: a file that
//! came in is matched against the tracks gone in the last 30 days.
//!
//! Kept in `identity.json` beside the index. Every move is recorded with a
//! number, so a page that keeps playlists of its own can follow them later
//! (`moves_since`).

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Mutex;

use base64::Engine;
use serde::{Deserialize, Serialize};

use super::index::Track;

/// Fingerprint words kept per track (each ~0.124 s: ~25 s of sound).
pub const PRINT_LEN: usize = 200;
/// Below this share of differing bits two prints are one recording (the
/// same recording sits well under 0.1, MP3 against FLAC a little higher;
/// different recordings near 0.5).
pub const SAME_BELOW: f64 = 0.22;
/// How long a track gone from the disk waits to come back, seconds.
pub const GONE_FOR_S: u64 = 30 * 86_400;
/// Moves kept for pages to follow.
pub const MOVES_KEPT: usize = 500;

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Kept {
    pub size: u64,
    pub mtime: u64,
    /// The first PRINT_LEN fingerprint words, little-endian, base64.
    pub p: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Gone {
    pub id: String,
    pub path: String,
    pub at: u64,
    pub title: String,
    pub artist: String,
    pub dur: f64,
    pub size: u64,
    pub mtime: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Move {
    pub seq: u64,
    pub id: String,
    pub from: String,
    pub to: String,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Store {
    next: u64,
    /// Path → id, for the tracks there are.
    ids: HashMap<String, String>,
    /// Id → its fingerprint, as the file was when printed.
    prints: HashMap<String, Kept>,
    gone: Vec<Gone>,
    /// Ids given anew by a scan, not yet compared by sound with the gone.
    fresh: Vec<String>,
    moves: VecDeque<Move>,
    seq: u64,
}

pub struct Identity {
    file: Option<PathBuf>,
    s: Mutex<Store>,
}

fn now_s() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn norm(s: &str) -> String {
    s.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
}

/// The words of a print, as kept.
pub fn pack(raw: &[u32]) -> String {
    let bytes: Vec<u8> = raw.iter().take(PRINT_LEN).flat_map(|w| w.to_le_bytes()).collect();
    base64::engine::general_purpose::STANDARD_NO_PAD.encode(bytes)
}

pub fn unpack(p: &str) -> Vec<u32> {
    base64::engine::general_purpose::STANDARD_NO_PAD
        .decode(p)
        .map(|b| b.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect())
        .unwrap_or_default()
}

/// Words one print may be moved against the other (~15 s): an encoder's
/// delay, a longer silence, an intro cut shorter.
const SHIFT: i32 = 120;
/// The least overlap compared (~6 s).
const OVERLAP: usize = 48;

/// The least share of differing bits over shifts of one print against the other.
pub fn distance(a: &[u32], b: &[u32]) -> f64 {
    let mut best = 1.0f64;
    for shift in -SHIFT..=SHIFT {
        if shift.unsigned_abs() as usize >= a.len().max(b.len()) {
            continue;
        }
        let (x, y) = if shift >= 0 {
            if shift as usize >= a.len() { continue }
            (&a[shift as usize..], b)
        } else {
            if (-shift) as usize >= b.len() { continue }
            (a, &b[(-shift) as usize..])
        };
        let n = x.len().min(y.len());
        if n < OVERLAP {
            continue;
        }
        let bits: u32 = x.iter().zip(y).take(n).map(|(p, q)| (p ^ q).count_ones()).sum();
        best = best.min(bits as f64 / (32 * n) as f64);
    }
    best
}

/// Whether two prints are one recording, and how far apart they are.
pub fn same(a: &[u32], b: &[u32]) -> (bool, f64) {
    let d = distance(a, b);
    (d < SAME_BELOW, d)
}

/// A track gone whose cheap signs say it is `t`: the same size and time (a
/// move), or the same title, artist and length (a copy in another format).
fn cheap_match(g: &Gone, t: &Track) -> bool {
    if g.size == t.size && g.mtime == t.mtime && g.size > 0 {
        return true;
    }
    let title = norm(&t.tags.title);
    !title.is_empty()
        && title == norm(&g.title)
        && norm(&t.tags.artist) == norm(&g.artist)
        && (t.tags.duration_s - g.dur).abs() <= 2.0
        && t.tags.duration_s > 0.0
}

impl Identity {
    pub fn open(file: Option<PathBuf>) -> Identity {
        let s = file
            .as_ref()
            .and_then(|f| std::fs::read(f).ok())
            .and_then(|b| serde_json::from_slice::<Store>(&b).ok())
            .unwrap_or_default();
        Identity { file, s: Mutex::new(s) }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Store> {
        self.s.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn save(&self, s: &Store) {
        let Some(f) = &self.file else { return };
        if let Some(d) = f.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let tmp = f.with_extension("json.tmp");
        if serde_json::to_vec(s).ok().is_some_and(|b| std::fs::write(&tmp, b).is_ok()) {
            let _ = std::fs::rename(&tmp, f);
        }
    }

    fn new_id(s: &mut Store) -> String {
        s.next += 1;
        // Time and a counter: unique on this machine, readable in a log.
        format!("t{:x}{:04x}", now_s(), s.next & 0xffff)
    }

    fn record(s: &mut Store, id: &str, from: &str, to: &str) {
        s.seq += 1;
        let seq = s.seq;
        s.moves.push_back(Move { seq, id: id.to_string(), from: from.to_string(), to: to.to_string() });
        while s.moves.len() > MOVES_KEPT {
            s.moves.pop_front();
        }
    }

    /// After a scan: gives every track its id (`before`: the tracks of the
    /// scan before, `now`: this scan's, whose `id` is set here). Returns the
    /// moves it saw (from, to).
    pub fn reconcile(&self, before: &[Track], now: &mut [Track]) -> Vec<(String, String)> {
        let at = now_s();
        let mut s = self.lock();
        let here: HashSet<String> = now.iter().map(|t| t.path.clone()).collect();
        let held: HashSet<String> = s.ids.iter().filter(|(p, _)| here.contains(p.as_str())).map(|(_, v)| v.clone()).collect();
        // The tracks of the last scan that are no longer there, newest gone first.
        let mut vanished: Vec<Gone> = before
            .iter()
            .filter(|t| !here.contains(&t.path))
            .filter_map(|t| {
                let id = s.ids.get(&t.path).cloned().or_else(|| (!t.id.is_empty()).then(|| t.id.clone()))?;
                // Taken along already (the app's own move): not gone.
                if held.contains(&id) {
                    return None;
                }
                Some(Gone { id, path: t.path.clone(), at, title: t.tags.title.clone(), artist: t.tags.artist.clone(), dur: t.tags.duration_s, size: t.size, mtime: t.mtime })
            })
            .collect();
        let mut moves = Vec::new();
        for t in now.iter_mut() {
            if let Some(id) = s.ids.get(&t.path) {
                t.id = id.clone();
                continue;
            }
            // Kept in the index from before ids were kept here.
            if !t.id.is_empty() {
                s.ids.insert(t.path.clone(), t.id.clone());
                continue;
            }
            let found = vanished
                .iter()
                .position(|g| cheap_match(g, t))
                .map(|i| vanished.remove(i))
                .or_else(|| s.gone.iter().position(|g| cheap_match(g, t)).map(|i| s.gone.remove(i)));
            match found {
                Some(g) => {
                    t.id = g.id.clone();
                    // The print was of the old file: printed again when asked.
                    s.prints.remove(&g.id);
                    Self::record(&mut s, &g.id, &g.path, &t.path);
                    moves.push((g.path, t.path.clone()));
                }
                None => {
                    t.id = Self::new_id(&mut s);
                    s.fresh.push(t.id.clone());
                }
            }
            s.ids.insert(t.path.clone(), t.id.clone());
        }
        s.ids.retain(|p, _| here.contains(p.as_str()));
        s.gone.extend(vanished);
        s.gone.retain(|g| at.saturating_sub(g.at) < GONE_FOR_S);
        let live: HashSet<String> = s.ids.values().cloned().chain(s.gone.iter().map(|g| g.id.clone())).collect();
        s.prints.retain(|id, _| live.contains(id));
        s.fresh.retain(|id| live.contains(id));
        self.save(&s);
        moves
    }

    /// The tracks to print: no print kept for their id, or one of the file
    /// as it was before. (id, path, size, mtime)
    pub fn to_print(&self, tracks: &[Track]) -> Vec<(String, String, u64, u64)> {
        let s = self.lock();
        tracks
            .iter()
            .filter(|t| !t.id.is_empty())
            .filter(|t| s.prints.get(&t.id).is_none_or(|k| k.size != t.size || k.mtime != t.mtime))
            .map(|t| (t.id.clone(), t.path.clone(), t.size, t.mtime))
            .collect()
    }

    /// A print made; a fresh track is then matched by sound with the gone.
    /// Returns the move it makes: (path gone, path here, the id it takes).
    pub fn printed(&self, id: &str, path: &str, size: u64, mtime: u64, raw: &[u32]) -> Option<(String, String, String)> {
        let mut s = self.lock();
        s.prints.insert(id.to_string(), Kept { size, mtime, p: pack(raw) });
        let mut out = None;
        if let Some(i) = s.fresh.iter().position(|f| f == id) {
            s.fresh.remove(i);
            let mine: Vec<u32> = raw.iter().take(PRINT_LEN).copied().collect();
            let hit = s
                .gone
                .iter()
                .enumerate()
                .filter_map(|(gi, g)| s.prints.get(&g.id).map(|k| (gi, distance(&mine, &unpack(&k.p)))))
                .filter(|(_, d)| *d < SAME_BELOW)
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(gi, _)| gi);
            if let Some(gi) = hit {
                let g = s.gone.remove(gi);
                let kept = s.prints.remove(id);
                if let Some(k) = kept {
                    s.prints.insert(g.id.clone(), k);
                }
                s.ids.insert(path.to_string(), g.id.clone());
                Self::record(&mut s, &g.id, &g.path, path);
                out = Some((g.path, path.to_string(), g.id));
            }
        }
        self.save(&s);
        out
    }

    pub fn id_of(&self, path: &str) -> Option<String> {
        self.lock().ids.get(path).cloned()
    }

    pub fn path_of(&self, id: &str) -> Option<String> {
        self.lock().ids.iter().find(|(_, v)| v.as_str() == id).map(|(p, _)| p.clone())
    }

    /// The moves after `since`, and the last number.
    pub fn moves_since(&self, since: u64) -> (Vec<Move>, u64) {
        let s = self.lock();
        (s.moves.iter().filter(|m| m.seq > since).cloned().collect(), s.seq)
    }

    /// A move the app made itself (Upgrade, Restore): the id goes along.
    /// A file the library did not hold (a lost one restored) is recorded too:
    /// the playlists' rows of it follow.
    pub fn moved(&self, from: &str, to: &str) {
        let mut s = self.lock();
        let id = match s.ids.remove(from) {
            Some(id) => {
                s.ids.insert(to.to_string(), id.clone());
                s.prints.remove(&id);
                id
            }
            None => String::new(),
        };
        Self::record(&mut s, &id, from, to);
        self.save(&s);
    }

    /// The kept print of a path's track, if it is of the file as it is.
    pub fn print_of(&self, path: &str, size: u64, mtime: u64) -> Option<Vec<u32>> {
        let s = self.lock();
        let id = s.ids.get(path)?;
        s.prints.get(id).filter(|k| k.size == size && k.mtime == mtime).map(|k| unpack(&k.p))
    }

    /// Prints kept / tracks with an id.
    pub fn progress(&self) -> (usize, usize) {
        let s = self.lock();
        let ids: HashSet<&String> = s.ids.values().collect();
        (s.prints.keys().filter(|k| ids.contains(k)).count(), ids.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::tags::Tags;

    fn tr(path: &str, size: u64, title: &str, dur: f64) -> Track {
        Track {
            path: path.into(),
            size,
            mtime: size + 7,
            added: 1,
            id: String::new(),
            tags: Tags { title: title.into(), artist: "A".into(), duration_s: dur, ..Default::default() },
        }
    }
    fn print(seed: u32) -> Vec<u32> {
        let mut x = seed.wrapping_mul(2654435761).max(1);
        (0..PRINT_LEN)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                x
            })
            .collect()
    }
    fn noisy(p: &[u32], flips: u32) -> Vec<u32> {
        p.iter().enumerate().map(|(i, w)| w ^ ((1u32 << (i as u32 % 32)) * (i as u32 % 8 < flips) as u32)).collect()
    }

    #[test]
    fn ids_stay_across_scans_and_follow_a_move() {
        let id = Identity::open(None);
        let mut a = vec![tr("x/a.mp3", 100, "Song", 200.0), tr("x/b.mp3", 200, "Other", 100.0)];
        assert!(id.reconcile(&[], &mut a).is_empty());
        let (ia, ib) = (a[0].id.clone(), a[1].id.clone());
        assert_ne!(ia, ib);
        let mut again = vec![tr("x/a.mp3", 100, "Song", 200.0), tr("x/b.mp3", 200, "Other", 100.0)];
        id.reconcile(&a, &mut again);
        assert_eq!(again[0].id, ia);
        // Renamed (same size and time): the same track.
        let mut moved = vec![tr("y/A song.mp3", 100, "", 0.0), tr("x/b.mp3", 200, "Other", 100.0)];
        let m = id.reconcile(&again, &mut moved);
        assert_eq!(moved[0].id, ia);
        assert_eq!(m, vec![("x/a.mp3".to_string(), "y/A song.mp3".to_string())]);
        let (mv, seq) = id.moves_since(0);
        assert_eq!((mv.len(), seq), (1, 1));
        assert!(id.moves_since(1).0.is_empty());
    }

    #[test]
    fn a_copy_in_another_format_with_the_same_tags_is_the_same_track() {
        let id = Identity::open(None);
        let mut a = vec![tr("m/get some.mp3", 100, "Get Some", 361.0)];
        id.reconcile(&[], &mut a);
        let mut b = vec![tr("m/get some.flac", 9000, "Get Some", 360.4)];
        id.reconcile(&a, &mut b);
        assert_eq!(b[0].id, a[0].id);
    }

    #[test]
    fn a_new_file_is_matched_by_sound_with_a_track_gone() {
        let id = Identity::open(None);
        let mut a = vec![tr("m/warner_get_some.mp3", 100, "Get Some", 361.0)];
        id.reconcile(&[], &mut a);
        let p = print(3);
        assert!(id.printed(&a[0].id, &a[0].path, 100, 107, &p).is_none());
        // Comes back under other tags and another name, in FLAC.
        let mut b = vec![tr("m/Get Some (Original).flac", 9000, "Get Some (Original Mix)", 362.5)];
        id.reconcile(&a, &mut b);
        assert_ne!(b[0].id, a[0].id, "the cheap signs do not join them");
        let hit = id.printed(&b[0].id, &b[0].path, 9000, 9007, &noisy(&p, 2)).expect("joined by sound");
        assert_eq!(hit, ("m/warner_get_some.mp3".into(), "m/Get Some (Original).flac".into(), a[0].id.clone()));
        assert_eq!(id.id_of("m/Get Some (Original).flac"), Some(a[0].id.clone()));
    }

    #[test]
    fn another_recording_is_not_joined() {
        let id = Identity::open(None);
        let mut a = vec![tr("m/get some.mp3", 100, "Get Some", 361.0)];
        id.reconcile(&[], &mut a);
        id.printed(&a[0].id, &a[0].path, 100, 107, &print(3));
        let mut b = vec![tr("m/everybody.flac", 9000, "Everybody (Got To Get Some)", 300.0)];
        id.reconcile(&a, &mut b);
        assert!(id.printed(&b[0].id, &b[0].path, 9000, 9007, &print(99)).is_none());
        assert_ne!(id.id_of("m/everybody.flac"), Some(a[0].id.clone()));
    }

    #[test]
    fn prints_compare_through_a_small_shift_and_pack_round_trips() {
        let p = print(5);
        let shifted: Vec<u32> = std::iter::once(0).chain(p.iter().copied()).collect();
        assert!(same(&p, &shifted).0);
        // An intro 10 s (80 words) shorter.
        assert!(same(&p, &p[80..]).0 || p.len() - 80 < OVERLAP);
        for s in 1..20 {
            assert!(!same(&print(s), &print(s + 100)).0, "different prints stay apart over every shift");
        }
        assert!(!same(&p, &print(6)).0);
        assert_eq!(unpack(&pack(&p)), p);
    }

    #[test]
    fn the_app_s_own_move_takes_the_id_along() {
        let id = Identity::open(None);
        let mut a = vec![tr("m/a.mp3", 100, "Song", 200.0)];
        id.reconcile(&[], &mut a);
        id.moved("m/a.mp3", "m/a.flac");
        assert_eq!(id.id_of("m/a.flac"), Some(a[0].id.clone()));
        assert_eq!(id.path_of(&a[0].id), Some("m/a.flac".into()));
        assert_eq!(id.moves_since(0).0.len(), 1);
    }
}
