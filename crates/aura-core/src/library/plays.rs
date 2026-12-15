//! What is listened to: a play is a track heard for 30 s of its sound
//! (pauses and jumps do not count, a repeat from the start is a new play), a
//! skip is one left before that. Kept in the app's data (`plays.json`) by
//! the file's path; My Top, On repeat, Forgotten favourites, Never played and
//! Skipped a lot are read from it. Nothing leaves the computer.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// Seconds of sound that make a play (Anton 08.12).
pub const PLAY_S: f64 = 30.0;
/// Play times kept per track (enough for a year of a favourite).
const TIMES: usize = 600;
const DAY: u64 = 86_400;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Rec {
    pub plays: u32,
    pub skips: u32,
    /// The last play, Unix seconds.
    pub last: u64,
    /// The latest plays' times, oldest first.
    pub times: Vec<u64>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Store {
    pub tracks: HashMap<String, Rec>,
    /// Seconds of music heard per day (Unix day number).
    pub days: BTreeMap<u64, f64>,
}

/// One listening: which track, how long it has been heard, whether it counted.
#[derive(Default)]
pub struct Listen {
    cur: Option<(u64, String)>,
    pos: f64,
    heard: f64,
    counted: bool,
}

/// What a tick found.
#[derive(Debug, PartialEq)]
pub enum Event {
    Play(String),
    Skip(String),
}

impl Listen {
    /// One look at what is heard (`heard()`: track, file, second, state 0 =
    /// playing) `dt` seconds after the last. Returns what ended or counted,
    /// and the seconds of sound heard since the last look.
    pub fn tick(&mut self, now: Option<(u64, String, f64, u8)>, dt: f64) -> (Vec<Event>, f64) {
        let mut ev = Vec::new();
        let mut gained = 0.0;
        let Some((track, path, pos, state)) = now else {
            self.end(&mut ev);
            return (ev, 0.0);
        };
        let same = self.cur.as_ref().is_some_and(|(t, p)| *t == track && *p == path);
        // Back to the start of the same track (a repeat): a new listening.
        let again = same && pos + 5.0 < self.pos && pos < 3.0;
        if !same || again {
            self.end(&mut ev);
            *self = Listen { cur: Some((track, path.clone())), pos, heard: 0.0, counted: false };
            return (ev, 0.0);
        }
        let d = pos - self.pos;
        self.pos = pos;
        if state == 0 && d > 0.0 && d <= dt * 2.0 + 0.5 {
            self.heard += d;
            gained = d;
        }
        if !self.counted && self.heard >= PLAY_S {
            self.counted = true;
            ev.push(Event::Play(path));
        }
        (ev, gained)
    }

    fn end(&mut self, ev: &mut Vec<Event>) {
        if let Some((_, p)) = self.cur.take() {
            if !self.counted && self.heard >= 1.0 {
                ev.push(Event::Skip(p));
            }
        }
        self.heard = 0.0;
        self.counted = false;
    }
}

fn now_s() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// A file that is not a stream (a radio's or a live input's path is no file).
fn is_file_path(p: &str) -> bool {
    !p.contains("://") && std::path::Path::new(p).is_file()
}

pub struct Plays {
    file: Option<PathBuf>,
    store: Mutex<Store>,
    dirty: AtomicBool,
}

impl Store {
    pub fn add(&mut self, e: &Event, at: u64) {
        match e {
            Event::Play(p) => {
                let r = self.tracks.entry(p.clone()).or_default();
                r.plays += 1;
                r.last = at;
                r.times.push(at);
                if r.times.len() > TIMES {
                    let cut = r.times.len() - TIMES;
                    r.times.drain(..cut);
                }
            }
            Event::Skip(p) => self.tracks.entry(p.clone()).or_default().skips += 1,
        }
    }

    /// Plays of each track in `[from, to)` (all of them with no window).
    fn counts(&self, window: Option<(u64, u64)>) -> Vec<(&str, u32)> {
        let mut v: Vec<(&str, u32)> = self
            .tracks
            .iter()
            .map(|(p, r)| {
                let n = match window {
                    None => r.plays,
                    Some((a, b)) => r.times.iter().filter(|&&t| t >= a && t < b).count() as u32,
                };
                (p.as_str(), n)
            })
            .filter(|(_, n)| *n > 0)
            .collect();
        v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| self.tracks[b.0].last.cmp(&self.tracks[a.0].last)));
        v
    }

    /// The chart for a period of `period` seconds ending `now` (None: all
    /// time): each track's plays and its place in the period before (all
    /// time: a week ago), for the arrows.
    pub fn top(&self, now: u64, period: Option<u64>, limit: usize) -> Vec<Top> {
        let (cur, prev) = match period {
            Some(p) => (self.counts(Some((now - p.min(now), now + 1))), self.counts(Some((now.saturating_sub(2 * p), now - p.min(now))))),
            None => {
                let week = now.saturating_sub(7 * DAY);
                let mut before: Vec<(&str, u32)> = self
                    .tracks
                    .iter()
                    .map(|(p, r)| (p.as_str(), r.plays - r.times.iter().filter(|&&t| t >= week).count().min(r.plays as usize) as u32))
                    .filter(|(_, n)| *n > 0)
                    .collect();
                before.sort_by(|a, b| b.1.cmp(&a.1));
                (self.counts(None), before)
            }
        };
        let was: HashMap<&str, usize> = prev.iter().enumerate().map(|(i, (p, _))| (*p, i + 1)).collect();
        cur.into_iter()
            .take(limit)
            .enumerate()
            .map(|(i, (p, n))| {
                let r = &self.tracks[p];
                Top { path: p.to_string(), plays: n, all: r.plays, skips: r.skips, last: r.last, rank: i + 1, was: was.get(p).copied() }
            })
            .collect()
    }

    /// Seconds heard from `from` on.
    pub fn heard_since(&self, from: u64) -> f64 {
        self.days.range(from / DAY..).map(|(_, s)| s).sum()
    }

    /// The hour of day most listened in (local hours are the page's: UTC here).
    pub fn played_paths(&self) -> impl Iterator<Item = (&String, &Rec)> {
        self.tracks.iter()
    }
}

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Top {
    pub path: String,
    pub plays: u32,
    pub all: u32,
    pub skips: u32,
    pub last: u64,
    pub rank: usize,
    /// The place in the period before; None: new in the chart.
    pub was: Option<usize>,
}

impl Plays {
    pub fn open(file: Option<PathBuf>) -> Arc<Plays> {
        let store = file.as_ref().and_then(|f| std::fs::read(f).ok()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Arc::new(Plays { file, store: Mutex::new(store), dirty: AtomicBool::new(false) })
    }

    #[cfg(test)]
    pub fn put(&self, path: &str, rec: Rec) {
        self.store.lock().unwrap().tracks.insert(path.to_string(), rec);
    }

    pub fn with<R>(&self, f: impl FnOnce(&Store) -> R) -> R {
        f(&self.store.lock().unwrap_or_else(|p| p.into_inner()))
    }

    fn save(&self) {
        let Some(f) = &self.file else { return };
        if !self.dirty.swap(false, Ordering::SeqCst) {
            return;
        }
        let body = serde_json::to_vec(&*self.store.lock().unwrap_or_else(|p| p.into_inner())).unwrap_or_default();
        if let Some(d) = f.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let tmp = f.with_extension("tmp");
        if std::fs::write(&tmp, body).is_ok() {
            let _ = std::fs::rename(&tmp, f);
        }
    }

    /// A file renamed or moved (the Organizer): its plays go along.
    pub fn moved(&self, from: &str, to: &str) {
        let mut s = self.store.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(r) = s.tracks.remove(from) {
            // Played already under its new name (heard before the move was
            // told): the two add up.
            let to = s.tracks.entry(to.to_string()).or_default();
            to.plays += r.plays;
            to.skips += r.skips;
            to.last = to.last.max(r.last);
            to.times.extend(r.times);
            to.times.sort_unstable();
            if to.times.len() > TIMES {
                let cut = to.times.len() - TIMES;
                to.times.drain(..cut);
            }
            self.dirty.store(true, Ordering::SeqCst);
        }
    }

    /// Listens on a thread of its own: once a second, `heard` says what is
    /// heard; a play is written at once, the rest every half minute.
    pub fn listen(self: &Arc<Self>, heard: impl Fn() -> Option<(u64, String, f64, u8)> + Send + 'static) {
        let me = self.clone();
        let _ = std::thread::Builder::new().name("plays".into()).spawn(move || {
            let mut l = Listen::default();
            let mut since_save = 0u32;
            loop {
                std::thread::sleep(Duration::from_secs(1));
                let now = heard().filter(|h| is_file_path(&h.1));
                let (ev, gained) = l.tick(now, 1.0);
                let at = now_s();
                let counted = ev.iter().any(|e| matches!(e, Event::Play(_)));
                if !ev.is_empty() || gained > 0.0 {
                    let mut s = me.store.lock().unwrap_or_else(|p| p.into_inner());
                    for e in &ev {
                        s.add(e, at);
                    }
                    *s.days.entry(at / DAY).or_default() += gained;
                    me.dirty.store(true, Ordering::SeqCst);
                }
                since_save += 1;
                if counted || since_save >= 30 {
                    since_save = 0;
                    me.save();
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(track: u64, p: &str, pos: f64) -> Option<(u64, String, f64, u8)> {
        Some((track, p.to_string(), pos, 0))
    }

    #[test]
    fn a_move_onto_a_file_played_already_adds_the_plays_up() {
        let p = Plays::open(None);
        {
            let mut s = p.store.lock().unwrap();
            s.tracks.insert("a.mp3".into(), Rec { plays: 7, skips: 0, last: 50, times: vec![10, 50] });
            s.tracks.insert("a.flac".into(), Rec { plays: 1, skips: 1, last: 60, times: vec![60] });
        }
        p.moved("a.mp3", "a.flac");
        let s = p.store.lock().unwrap();
        assert!(!s.tracks.contains_key("a.mp3"));
        let r = &s.tracks["a.flac"];
        assert_eq!((r.plays, r.skips, r.last), (8, 1, 60));
        assert_eq!(r.times, vec![10, 50, 60]);
    }

    #[test]
    fn thirty_seconds_of_sound_make_one_play() {
        let mut l = Listen::default();
        let mut plays = 0;
        for s in 0..=200 {
            let (ev, _) = l.tick(h(1, "a.flac", s as f64), 1.0);
            plays += ev.iter().filter(|e| matches!(e, Event::Play(_))).count();
            if s == 29 {
                assert_eq!(plays, 0);
            }
        }
        assert_eq!(plays, 1);
    }

    #[test]
    fn pauses_and_jumps_do_not_count() {
        let mut l = Listen::default();
        l.tick(h(1, "a", 0.0), 1.0);
        // Paused at 10 s for a minute.
        for _ in 0..60 {
            let (ev, g) = l.tick(Some((1, "a".into(), 10.0, 1)), 1.0);
            assert!(ev.is_empty());
            assert_eq!(g, 0.0);
        }
        // A seek to 200 s: not heard.
        let (_, g) = l.tick(h(1, "a", 200.0), 1.0);
        assert_eq!(g, 0.0);
        for s in 201..220 {
            assert!(l.tick(h(1, "a", s as f64), 1.0).0.is_empty());
        }
        // Left after 19 s: a skip.
        let (ev, _) = l.tick(h(2, "b", 0.0), 1.0);
        assert_eq!(ev, vec![Event::Skip("a".into())]);
    }

    #[test]
    fn a_repeat_from_the_start_is_a_new_play() {
        let mut l = Listen::default();
        let mut plays = 0;
        for round in 0..2 {
            for s in 0..40 {
                let (ev, _) = l.tick(h(7, "a", s as f64), 1.0);
                plays += ev.len();
                let _ = round;
            }
        }
        assert_eq!(plays, 2);
        // Stopped after a counted play: no skip.
        assert!(l.tick(None, 1.0).0.is_empty());
    }

    #[test]
    fn the_chart_and_its_arrows() {
        let mut s = Store::default();
        let now = 100 * DAY;
        let at = |d: u64| now - d * DAY;
        for _ in 0..5 { s.add(&Event::Play("a".into()), at(2)); }
        for _ in 0..3 { s.add(&Event::Play("b".into()), at(1)); }
        // Last week b led.
        for _ in 0..9 { s.add(&Event::Play("b".into()), at(10)); }
        s.add(&Event::Play("a".into()), at(9));
        s.add(&Event::Skip("c".into()), at(1));
        let week = s.top(now, Some(7 * DAY), 10);
        assert_eq!(week.iter().map(|t| (t.path.as_str(), t.plays, t.was)).collect::<Vec<_>>(), vec![("a", 5, Some(2)), ("b", 3, Some(1))]);
        let all = s.top(now, None, 10);
        assert_eq!(all[0].path, "b");
        assert_eq!(all[0].plays, 12);
        assert_eq!(s.tracks["c"].skips, 1);
        assert!(s.top(now, Some(7 * DAY), 10).iter().all(|t| t.path != "c"));
    }
}
